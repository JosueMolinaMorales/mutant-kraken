import kotlin.test.Test
import kotlin.test.assertEquals

class ShapesTest {
    @Test
    fun areas() {
        assertEquals(2, area(Shape.Circle(2)))
        assertEquals(3, area(Shape.Square(3)))
        TestHelper.checkEqual(TestHelper.expectedArea(2, 5), area(Shape.Rect(2, 5)))
    }
}
