sealed class Shape {
    data class Circle(val r: Int) : Shape()
    data class Square(val side: Int) : Shape()
    data class Rect(val w: Int, val h: Int) : Shape()
}

// Exhaustive `when` without `else`: removing a branch stops the build.
fun area(shape: Shape): Int =
    when (shape) {
        is Shape.Circle -> shape.r
        is Shape.Square -> shape.side
        is Shape.Rect -> shape.w + shape.h
    }
