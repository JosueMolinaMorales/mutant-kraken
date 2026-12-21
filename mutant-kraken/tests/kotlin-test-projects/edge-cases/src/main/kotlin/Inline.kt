inline fun applyTwice(x: Int, f: (Int) -> Int): Int {
    return f(f(x))
}

fun scale(x: Int, factor: Int = 2): Int {
    return x * factor
}
