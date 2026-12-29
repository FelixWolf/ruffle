//! Isolation of untrusted child movies from the movie that hosts them.
//!
//! Flash Player gave every domain its own security sandbox: a SWF loaded from another domain
//! couldn't script the SWF that loaded it, nor the web page around it. Applications that show
//! user-made SWFs depend on that. This module brings back the part of it that protects the *host*.
//!
//! ## Which movies are isolated
//!
//! Isolation is active when the root movie comes from the same origin as the web page, i.e. when
//! the root movie has something to protect. A movie loaded into such a player is isolated if
//!  - it comes from another origin than the root movie, or
//!  - it was loaded from bytes (we can't tell where those came from), unless the host explicitly
//!    loaded it into its own application domain, or
//!  - whatever loaded it is isolated.
//!
//! ## What that means
//!
//!  - **Principal.** Every activation knows whether it acts on behalf of an isolated movie
//!    (`Activation::isolated_by`). Player built-ins inherit it from their caller, and references
//!    to built-in functions remember who obtained them, so handing `ExternalInterface.call` to the
//!    host as a callback gains nothing.
//!  - **Membrane.** Bytecode of an isolated movie can't get hold of objects belonging to the host:
//!    they turn into `null` when they're about to enter its operand stack. Plain objects, arrays,
//!    functions and events pass, so the host can still offer an API on purpose.
//!  - **Stage.** The stage is visible (content likes to check for it), but not usable.
//!  - **Prototypes** of the player's classes are shared by all movies, so isolated ones can't
//!    change them.
//!  - **Privileges.** No access to the page's scripts, to the host's shared objects, to the
//!    browser's cookies, or to navigation of the page itself.
//!
//! The host can access isolated movies without restrictions.

use crate::avm1::Activation as Avm1Activation;
use crate::avm2::object::maybe_int_property;
use crate::avm2::{Activation as Avm2Activation, Error as Avm2Error};
use crate::avm2::{
    Class, Domain, FunctionObject, Method, Object as Avm2Object, TObject as _, Value,
};
use crate::backend::navigator::NavigationMethod;
use crate::context::UpdateContext;
use crate::display_object::{DisplayObject, TDisplayObject};
use crate::tag_utils::SwfMovie;
use indexmap::IndexMap;
use ruffle_macros::istr;
use std::sync::Arc;
use url::Url;

/// Whether the root movie is trusted by the web page, and has to be protected from its children.
pub fn is_active(context: &UpdateContext<'_>) -> bool {
    let Some(page) = context.page_url.as_deref().and_then(|p| Url::parse(p).ok()) else {
        return false;
    };
    match page.join(context.root_swf.url()) {
        Ok(root) => page.origin().is_tuple() && root.origin() == page.origin(),
        Err(_) => false,
    }
}

/// Whether a movie loaded from `url` has to be isolated.
pub fn should_isolate(
    context: &UpdateContext<'_>,
    url: &str,
    untrusted_bytes: bool,
    loader_isolated: bool,
) -> bool {
    if loader_isolated {
        return true;
    }
    if !is_active(context) {
        return false;
    }
    if untrusted_bytes {
        return true;
    }
    let page = context.page_url.as_deref().and_then(|p| Url::parse(p).ok());
    let same_origin = page.is_some_and(|page| {
        page.join(url)
            .is_ok_and(|movie| movie.origin() == page.origin())
    });
    !same_origin
}

/// Whether definitions of the host are visible in the given domain.
pub fn is_host_domain<'gc>(context: &UpdateContext<'gc>, domain: Domain<'gc>) -> bool {
    let host = context.avm2.stage_domain();
    let mut current = Some(domain);
    while let Some(domain) = current {
        if domain == host {
            return true;
        }
        current = domain.parent_domain();
    }
    false
}

/// Determines on behalf of which isolated movie a method is going to run, if any.
pub fn principal_for_call<'gc>(
    method: Method<'gc>,
    callee: Option<FunctionObject<'gc>>,
    caller: &Avm2Activation<'_, 'gc>,
) -> Option<Arc<SwfMovie>> {
    let unit = method.translation_unit();
    if unit.is_isolated() {
        return Some(unit.movie());
    }
    // Built-ins act for whoever called them or obtained the reference to them. The host's
    // own functions act for the host.
    let inherited = callee
        .and_then(|c| c.isolated_by())
        .or_else(|| caller.isolated_by());
    if inherited.is_some() && unit.is_builtin() {
        inherited.cloned()
    } else {
        None
    }
}

/// The principal to remember in a new reference to `method`.
pub fn principal_for_reference<'gc>(
    method: Method<'gc>,
    activation: &Avm2Activation<'_, 'gc>,
) -> Option<Arc<SwfMovie>> {
    let isolated_by = activation.isolated_by()?;
    method
        .translation_unit()
        .is_builtin()
        .then(|| isolated_by.clone())
}

/// Refuses calls of built-in methods on the stage by isolated movies.
pub fn check_receiver<'gc>(
    activation: &mut Avm2Activation<'_, 'gc>,
    method: Method<'gc>,
    receiver: Value<'gc>,
) -> Result<(), Avm2Error<'gc>> {
    if method.translation_unit().is_builtin() && is_stage(receiver) {
        return Err(crate::avm2::make_error_2070(activation));
    }
    Ok(())
}

fn is_stage(value: Value<'_>) -> bool {
    matches!(value, Value::Object(object)
        if object.as_display_object().is_some_and(|d| d.as_stage().is_some()))
}

/// Refuses to hand the pixels or data of an object of the host (or the stage) to an isolated movie.
pub fn check_readable<'gc>(
    activation: &mut Avm2Activation<'_, 'gc>,
    object: Avm2Object<'gc>,
) -> Result<(), Avm2Error<'gc>> {
    if activation.isolated_by().is_some() && (is_stage(object.into()) || !is_visible(object)) {
        return Err(crate::avm2::make_error_2070(activation));
    }
    Ok(())
}

/// The membrane: what an isolated movie gets to see instead of the given value.
#[inline]
pub fn filter<'gc>(value: Value<'gc>) -> Value<'gc> {
    match value {
        Value::Object(object) if !is_visible(object) => Value::Null,
        _ => value,
    }
}

/// Whether an object is the prototype of one of the player's classes. These are shared by all movies.
pub fn is_shared_prototype<'gc>(
    activation: &mut Avm2Activation<'_, 'gc>,
    value: Value<'gc>,
) -> bool {
    let Value::Object(object) = value else {
        return false;
    };
    let key = maybe_int_property(istr!(activation, "constructor"));
    let base = object.base();
    let constructor = base.values().get(&key).map(|p| p.value);
    let Some(class) = constructor
        .and_then(|c| c.as_object())
        .and_then(|c| c.as_class_object())
    else {
        return false;
    };
    matches!(class_owner(class.inner_class_definition()), Owner::Builtin)
        && class.prototype() == object
}

enum Owner {
    Host,
    Isolated,
    Builtin,
}

fn class_owner(class: Class<'_>) -> Owner {
    match class.translation_unit() {
        Some(unit) if unit.is_isolated() => Owner::Isolated,
        Some(unit) if !unit.is_builtin() => Owner::Host,
        _ => Owner::Builtin,
    }
}

/// Whether isolated movies may hold a reference to this object.
///
/// Note that the class of a class object, and that of a script's global object, belong to the movie
/// that defines them, so this covers these as well.
pub fn is_visible(object: Avm2Object<'_>) -> bool {
    match class_owner(object.instance_class()) {
        Owner::Host => return false,
        Owner::Isolated => return true,
        Owner::Builtin => {}
    }
    if let Some(info) = object.as_loader_info_object() {
        return info.loader_stream().movie().is_isolated()
            || info
                .loader()
                .is_some_and(|loader| is_display_object_visible(loader.display_object()));
    }
    if let Some(display_object) = object.as_display_object() {
        return display_object.as_stage().is_some() || is_display_object_visible(display_object);
    }
    true
}

/// Whether this object certainly belongs to an isolated movie (as opposed to being shared).
pub fn is_owned_by_isolated(object: Avm2Object<'_>) -> bool {
    match class_owner(object.instance_class()) {
        Owner::Host => false,
        Owner::Isolated => true,
        Owner::Builtin => object
            .as_display_object()
            .is_some_and(|d| d.as_stage().is_none() && is_display_object_visible(d)),
    }
}

fn is_display_object_visible(display_object: DisplayObject<'_>) -> bool {
    let mut current = Some(display_object);
    while let Some(object) = current {
        if object.movie().is_isolated() {
            return true;
        }
        if let Some(object2) = object.object2() {
            match class_owner(object2.instance_class()) {
                Owner::Host => return false,
                Owner::Isolated => return true,
                Owner::Builtin => {}
            }
        }
        // An instance of a player class, not associated with any particular movie: it belongs to
        // whoever it's attached to.
        current = object.parent();
    }
    false
}

/// Whether AVM1 code has to be treated as isolated.
///
/// All AVM1 movies in a player share their globals, so if the host is an AVM2 movie, no AVM1
/// code is trusted.
pub fn is_avm1_isolated(activation: &Avm1Activation<'_, '_>) -> bool {
    activation.base_clip().movie().is_isolated()
        || (activation.context.root_swf.is_action_script_3() && is_active(activation.context))
}

/// Opens a URL, on behalf of an isolated movie if `isolated` is set.
///
/// Isolated movies can open web pages, but only in a new tab, and without submitting forms.
pub fn navigate(
    context: &mut UpdateContext<'_>,
    isolated: bool,
    url: &str,
    target: &str,
    vars_method: Option<(NavigationMethod, IndexMap<String, String>)>,
) {
    if !isolated {
        context
            .navigator
            .navigate_to_url_normalized(url, target, vars_method);
        return;
    }
    match context.navigator.resolve_url(url) {
        Ok(resolved) if matches!(resolved.scheme(), "http" | "https" | "mailto") => {
            let vars_method = vars_method.map(|(_, vars)| (NavigationMethod::Get, vars));
            context
                .navigator
                .navigate_to_url(resolved.as_str(), "_blank", vars_method);
        }
        _ => tracing::warn!("Isolated movie tried to open a URL that isn't allowed"),
    }
}
