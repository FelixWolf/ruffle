package {
    import flash.display.DisplayObject;
    import flash.display.Loader;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.net.URLRequest;

    [SWF(width="400", height="400")]
    public class Test extends Sprite {
        private var wrapper:Sprite = new Sprite();
        private var loader:Loader = new Loader();

        public function Test() {
            wrapper.x = 50;
            wrapper.y = 50;
            wrapper.addChild(loader);
            addChild(wrapper);

            trace("// empty loader");
            check("origin", 50, 50);

            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, onComplete);
            loader.load(new URLRequest("loaded.swf"));
        }

        private function onComplete(e:Event):void {
            trace("// loaded");
            check("on the shape", 60, 60);
            check("in the bounds, off the shape", 110, 70);
            check("outside the bounds", 200, 200);

            loader.scaleX = 2;
            loader.scaleY = 2;
            trace("// loader scaled by 2");
            check("on the shape", 80, 100);
            check("in the bounds, off the shape", 110, 70);
            check("outside the bounds", 300, 300);

            // The mask is a sibling of the loader. It only clips, it isn't something to hit.
            var mask:Shape = new Shape();
            mask.graphics.beginFill(0xFFFFFF);
            mask.graphics.drawRect(0, 0, 100, 100);
            mask.graphics.endFill();
            loader.scaleX = 1;
            loader.scaleY = 1;
            wrapper.addChildAt(mask, 0);
            loader.mask = mask;
            trace("// loader masked by a shape");
            check("on the shape", 60, 60);
            check("in the bounds, off the shape", 110, 70);
            check("outside the bounds", 200, 200);
        }

        private function check(name:String, x:Number, y:Number):void {
            trace(name);
            checkObject("wrapper", wrapper, x, y);
            checkObject("loader", loader, x, y);
            if (loader.content != null) {
                checkObject("content", loader.content, x, y);
            }
        }

        private function checkObject(name:String, obj:DisplayObject, x:Number, y:Number):void {
            trace("  " + name + ": bounds=" + obj.hitTestPoint(x, y, false)
                + " shape=" + obj.hitTestPoint(x, y, true));
        }
    }
}
