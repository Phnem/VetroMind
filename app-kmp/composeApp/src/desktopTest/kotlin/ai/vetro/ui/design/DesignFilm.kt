package ai.vetro.ui.design

import androidx.compose.runtime.Composable
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.semantics.SemanticsConfiguration
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.unit.Density
import java.util.concurrent.ConcurrentLinkedQueue
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Runnable
import org.jetbrains.skia.Bitmap

/**
 * A screen drawn frame by frame outside of any window, with its animations and a finger on it. [pace] is the real time of
 * a frame in milliseconds, for screens that wait for a clock or for an answer.
 */
@OptIn(ExperimentalComposeUiApi::class)
internal class Film(
    width: Int, height: Int, scale: Float = 1f, fontScale: Float = 1f, private val pace: Long = 0, content: @Composable () -> Unit,
) : AutoCloseable {
    private val work = BetweenFrames()
    private val scene = ImageComposeScene((width * scale).toInt(), (height * scale).toInt(), Density(scale, fontScale), coroutineContext = work, content = content)
    private var time = 0L

    // A finger touches these pictures, nobody steers them with keys.
    init { Hands.onKeys = false }

    fun roll(frames: Int) = repeat(frames) {
        time += 33_333_333L
        work.run()
        scene.render(time).close()
        if (pace > 0) Thread.sleep(pace)
    }

    /** Touches the control called [label] and lets go of it, after [held] milliseconds of real time if they are given. */
    fun tap(label: String, held: Long = 0) {
        val finger = scene.place(label)
        scene.sendPointerEvent(PointerEventType.Press, finger, timeMillis = time / 1_000_000, type = PointerType.Touch)
        roll(2)
        val end = System.nanoTime() + held * 1_000_000
        while (System.nanoTime() < end) { Thread.sleep(33); roll(1) }
        scene.sendPointerEvent(PointerEventType.Release, finger, timeMillis = time / 1_000_000, type = PointerType.Touch)
    }

    /** The first node on the screen that fits, the topmost window first. */
    fun node(fits: (SemanticsConfiguration) -> Boolean): SemanticsNode? {
        fun find(node: SemanticsNode): SemanticsNode? = if (fits(node.config)) node else node.children.firstNotNullOfOrNull(::find)
        return scene.semanticsOwners.toList().asReversed().firstNotNullOfOrNull { find(it.unmergedRootSemanticsNode) }
    }

    /** The picture as PNG; [read] is told its texts. */
    fun picture(read: (List<Reading>) -> Unit = {}): ByteArray {
        work.run()
        return scene.render(time + 1L).use { image ->
            Bitmap.makeFromImage(image).use { read(scene.readings(it)) }
            image.encodeToData()!!.use { it.bytes }
        }
    }

    override fun close() = scene.close()
}

/**
 * Runs everything a screen starts on the thread that draws it, between two frames, as the app's own UI thread does.
 * Without it a delay() that ends during a frame wakes up on another thread and the two wait for each other for ever.
 */
private class BetweenFrames : CoroutineDispatcher() {
    private val waiting = ConcurrentLinkedQueue<Runnable>()
    override fun dispatch(context: CoroutineContext, block: Runnable) { waiting += block }
    fun run() { while (true) (waiting.poll() ?: return).run() }
}
