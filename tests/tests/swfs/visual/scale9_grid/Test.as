package {

import flash.display.BitmapData;
import flash.display.Bitmap;
import flash.display.DisplayObject;
import flash.display.Graphics;
import flash.display.Shape;
import flash.display.Sprite;
import flash.geom.Rectangle;

[SWF(width="400", height="300", backgroundColor="#ffffff")]
public class Test extends Sprite
{
    // The compiler turns this into a sprite with a scaling grid, containing a shape that has a
    // bitmap fill for each cell.
    [Embed(source="skin.png",
        scaleGridTop="9", scaleGridBottom="10", scaleGridLeft="9", scaleGridRight="10")]
    private static const Skin :Class;

    public function Test ()
    {
        // unscaled, scaled along both axes, along one axis, too small for the borders, flipped
        place(new Skin(), 10, 10, 18, 20);
        place(new Skin(), 40, 10, 110, 40);
        place(new Skin(), 160, 10, 18, 60);
        place(new Skin(), 190, 10, 9, 10);
        var flipped :DisplayObject = place(new Skin(), 260, 10, 50, 40);
        flipped.scaleX = -flipped.scaleX;

        // in a scaled parent, which scales the borders as well
        var parent :Sprite = new Sprite();
        parent.scaleX = parent.scaleY = 2;
        parent.x = 270;
        parent.y = 10;
        addChild(parent);
        var child :DisplayObject = new Skin();
        child.width = 50;
        child.height = 30;
        parent.addChild(child);

        // drawn at runtime, on a Sprite and on a Shape
        var sprite :Sprite = new Sprite();
        draw(sprite.graphics);
        sprite.scale9Grid = new Rectangle(10, 10, 20, 20);
        place(sprite, 10, 90, 120, 80);

        var shape :Shape = new Shape();
        draw(shape.graphics);
        shape.scale9Grid = new Rectangle(10, 10, 20, 20);
        place(shape, 140, 90, 60, 80);

        // hit tests outside of the rounded corner, in it (which would miss if the corner was
        // stretched), and in the center
        trace(sprite.hitTestPoint(8, 89, true));
        trace(sprite.hitTestPoint(12, 91, true));
        trace(sprite.hitTestPoint(70, 130, true));

        // a rotated object isn't sliced
        var rotated :DisplayObject = place(new Skin(), 260, 90, 50, 40);
        rotated.rotation = 45;

        // the size of the object it's called with doesn't matter to BitmapData.draw
        var skin :DisplayObject = new Skin();
        skin.width = 110;
        skin.height = 40;
        var data :BitmapData = new BitmapData(120, 50, true, 0xFFDDDDDD);
        data.draw(skin);
        place(new Bitmap(data), 10, 200, 120, 50);

        // but that of an object in it does
        var holder :Sprite = new Sprite();
        holder.addChild(skin);
        data = new BitmapData(120, 50, true, 0xFFDDDDDD);
        data.draw(holder);
        place(new Bitmap(data), 140, 200, 120, 50);
    }

    private function draw (g :Graphics) :void
    {
        g.lineStyle(2, 0x000000);
        g.beginFill(0x40A040);
        g.drawRoundRect(0, 0, 40, 40, 16, 16);
        g.endFill();
    }

    private function place (
        object :DisplayObject, x :Number, y :Number, width :Number, height :Number) :DisplayObject
    {
        object.x = x;
        object.y = y;
        object.width = width;
        object.height = height;
        addChild(object);
        return object;
    }
}
}
