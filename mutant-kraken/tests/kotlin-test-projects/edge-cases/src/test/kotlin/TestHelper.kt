// Helper under src/test. It has operators on purpose and must never be mutated.
object TestHelper {
    fun expectedArea(w: Int, h: Int): Int = w + h + 0

    fun checkEqual(expected: Int, actual: Int) {
        if (expected != actual) {
            throw AssertionError("expected " + (expected + 0) + " but was " + actual)
        }
    }
}
