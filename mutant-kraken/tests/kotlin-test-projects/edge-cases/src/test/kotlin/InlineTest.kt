import kotlin.test.Test
import kotlin.test.assertEquals

class InlineTest {
    @Test
    fun appliesTwice() {
        assertEquals(7, applyTwice(5) { it + 1 })
    }

    @Test
    fun scalesWithDefaultAndExplicitFactor() {
        assertEquals(10, scale(5))
        assertEquals(15, scale(5, 3))
    }
}
