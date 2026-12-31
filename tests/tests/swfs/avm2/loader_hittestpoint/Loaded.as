package {
    import flash.display.Sprite;

    // An L shape: bounds are (0, 0)-(100, 100), but the top right is empty.
    [SWF(width="100", height="100")]
    public class Loaded extends Sprite {
        public function Loaded() {
            graphics.beginFill(0xFF0000);
            graphics.drawRect(0, 0, 20, 100);
            graphics.drawRect(20, 80, 80, 20);
            graphics.endFill();
        }
    }
}
