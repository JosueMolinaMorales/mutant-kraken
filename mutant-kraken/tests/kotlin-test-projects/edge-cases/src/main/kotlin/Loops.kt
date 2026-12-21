// Mutating `i++` (to `i--` or to nothing) makes this loop run for ever.
fun countUp(n: Long): Long {
    var i = 0L
    while (i < n) {
        i++
    }
    return i
}
