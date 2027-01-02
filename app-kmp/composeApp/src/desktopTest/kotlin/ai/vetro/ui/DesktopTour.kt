package ai.vetro.ui

import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.awt.ComposeWindow
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import java.awt.Component
import java.awt.EventQueue
import java.awt.Point
import java.awt.Window
import java.awt.event.InputEvent
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import java.awt.event.MouseWheelEvent
import java.io.File
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import javax.swing.SwingUtilities
import kotlin.math.hypot
import kotlin.test.Test
import kotlin.test.assertEquals

/**
 * Walks through the real desktop app in its own window, as a person with a mouse would. Runs only when asked to:
 * `tools/desktop_tour.py` starts it, films the window and saves the pictures. The mouse of the computer stays free:
 * events go straight to the window. The steps only open and look; nothing is sent, deleted or changed but the theme,
 * which is put back.
 */
@OptIn(ExperimentalComposeUiApi::class)
class DesktopTour {
    private val film = System.getenv("VETRO_TOUR")?.toIntOrNull()
    private val socket = DatagramSocket()
    private val window by lazy { Window.getWindows().filterIsInstance<ComposeWindow>().first { it.title == "Vetro Mind" } }
    private val missing = mutableListOf<String>()
    private var mouse = Point(680, 420)

    /** How long the window did not answer during a step, and what its thread was busy with (`VETRO_TOUR_TIMES=1`). */
    private inner class Stalls : Thread("stalls") {
        private val stops = mutableListOf<Long>()
        private val stacks = mutableListOf<Array<StackTraceElement>>()

        init { isDaemon = true }

        override fun run() {
            var ui: Thread? = null
            EventQueue.invokeAndWait { ui = currentThread() }
            while (true) {
                val asked = System.nanoTime()
                val answered = java.util.concurrent.CountDownLatch(1)
                EventQueue.invokeLater { answered.countDown() }
                val seen = mutableListOf<Array<StackTraceElement>>()
                while (!answered.await(3, java.util.concurrent.TimeUnit.MILLISECONDS)) seen += ui!!.stackTrace
                val took = (System.nanoTime() - asked) / 1_000_000
                if (took >= 25) synchronized(stops) { stops += took; stacks += seen }
                sleep(2)
            }
        }

        fun report(step: String) = synchronized(stops) {
            println("STALL ${stops.maxOrNull() ?: 0} ms longest, ${stops.sum()} ms in ${stops.size}: $step")
            val all = stacks.size.coerceAtLeast(1)
            fun top(title: String, count: Int, names: (Array<StackTraceElement>) -> Collection<String>) =
                stacks.flatMap { names(it).toSet() }.groupingBy { it }.eachCount().entries.sortedByDescending { it.value }.take(count)
                    .forEach { println("STALL   $title ${it.value * 100 / all}% ${it.key}") }
            if ((stops.maxOrNull() ?: 0) >= 50) {
                top("leaf", 6) { s -> listOfNotNull(s.firstOrNull()?.let { "${it.className}.${it.methodName}" }) }
                top("ours", 12) { s -> s.filter { it.className.startsWith("ai.vetro") && "DesktopTour" !in it.className }.map { "${it.className}.${it.methodName}:${it.lineNumber}" } }
                top("load", 1) { s -> if (s.any { it.className.endsWith("ClassLoader") || it.methodName == "linkCallSite" }) listOf("class loading") else emptyList() }
            }
            stops.clear(); stacks.clear()
        }
    }

    private fun tell(text: String) {
        val bytes = text.toByteArray()
        socket.send(DatagramPacket(bytes, bytes.size, InetAddress.getLoopbackAddress(), film!!))
    }

    private fun <T> onUi(block: () -> T): T {
        var result: Result<T>? = null
        EventQueue.invokeAndWait { result = runCatching(block) }
        return result!!.getOrThrow()
    }

    private fun names(node: SemanticsNode): List<String> = node.config.run {
        getOrNull(SemanticsProperties.ContentDescription).orEmpty() + getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }
    }

    private fun all(): List<Pair<String, SemanticsNode>> = onUi {
        buildList {
            fun visit(node: SemanticsNode) { names(node).forEach { add(it to node) }; node.children.forEach(::visit) }
            window.semanticsOwners.toList().asReversed().forEach { visit(it.unmergedRootSemanticsNode) }
        }
    }

    /** The middle of what is called [label], in points of the window. Several alike: the [nth]. */
    private fun place(label: String, nth: Int = 0): Point? = onUi {
        val scale = window.graphicsConfiguration.defaultTransform.scaleX
        buildList {
            fun visit(node: SemanticsNode) {
                val box = node.boundsInWindow
                if (label in names(node) && box.width > 1 && box.height > 1) add(Point((box.center.x / scale).toInt(), (box.center.y / scale).toInt()))
                node.children.forEach(::visit)
            }
            window.semanticsOwners.toList().asReversed().forEach { visit(it.unmergedRootSemanticsNode) }
        }.getOrNull(nth)
    }

    private fun target(at: Point): Component = SwingUtilities.getDeepestComponentAt(window.contentPane, at.x, at.y) ?: window.contentPane

    private fun send(id: Int, at: Point, button: Int = MouseEvent.NOBUTTON, held: Int = 0) = onUi {
        val to = target(at)
        val p = SwingUtilities.convertPoint(window.contentPane, at, to)
        to.dispatchEvent(MouseEvent(to, id, System.currentTimeMillis(), held, p.x, p.y, if (button == 0) 0 else 1, false, button))
    }

    private fun move(to: Point) {
        val from = mouse
        val steps = (hypot((to.x - from.x).toDouble(), (to.y - from.y).toDouble()) / 28).toInt().coerceIn(6, 30)
        for (i in 1..steps) {
            val k = i.toDouble() / steps
            val ease = k * k * (3 - 2 * k)
            mouse = Point((from.x + (to.x - from.x) * ease).toInt(), (from.y + (to.y - from.y) * ease).toInt())
            send(MouseEvent.MOUSE_MOVED, mouse)
            tell("at ${mouse.x} ${mouse.y} 0")
            Thread.sleep(16)
        }
    }

    private fun click(label: String, nth: Int = 0, wait: Long = 1100): Boolean {
        var at: Point? = null
        for (attempt in 0 until 30) { at = place(label, nth); if (at != null) break; Thread.sleep(100) }
        if (at == null) { missing += label; println("TOUR no '$label'; here: ${all().map { it.first }.distinct().take(60)}"); return false }
        move(at); Thread.sleep(120)
        tell("at ${at.x} ${at.y} 1")
        send(MouseEvent.MOUSE_PRESSED, at, MouseEvent.BUTTON1, InputEvent.BUTTON1_DOWN_MASK)
        Thread.sleep(90)
        send(MouseEvent.MOUSE_RELEASED, at, MouseEvent.BUTTON1)
        tell("at ${at.x} ${at.y} 0")
        Thread.sleep(wait)
        return true
    }

    private fun wheel(turns: Int, at: Point = Point(window.contentPane.width / 2, window.contentPane.height / 2)) {
        move(at)
        repeat(kotlin.math.abs(turns)) {
            onUi {
                val to = target(at)
                val p = SwingUtilities.convertPoint(window.contentPane, at, to)
                to.dispatchEvent(MouseWheelEvent(to, MouseEvent.MOUSE_WHEEL, System.currentTimeMillis(), 0, p.x, p.y, 0, false, MouseWheelEvent.WHEEL_UNIT_SCROLL, 3, if (turns > 0) 1 else -1))
            }
            Thread.sleep(70)
        }
        Thread.sleep(500)
    }

    private fun key(code: Int) {
        for (id in listOf(KeyEvent.KEY_PRESSED, KeyEvent.KEY_RELEASED)) onUi {
            val to = window.focusOwner ?: target(mouse)
            to.dispatchEvent(KeyEvent(to, id, System.currentTimeMillis(), 0, code, KeyEvent.CHAR_UNDEFINED))
        }
        Thread.sleep(800)
    }

    private fun shot(name: String) { tell("shot $name"); Thread.sleep(250); println("TOUR $name: ${all().map { it.first }.distinct().joinToString(" | ").take(1500)}") }

    private fun size(width: Int, height: Int) { onUi { window.setSize(width, height) }; Thread.sleep(1200) }

    @Test
    fun walk() {
        if (film == null) return
        Thread { ai.vetro.main(emptyArray()) }.apply { isDaemon = true }.start()
        val until = System.currentTimeMillis() + 40_000
        while (Window.getWindows().none { it is ComposeWindow && it.isShowing }) { check(System.currentTimeMillis() < until); Thread.sleep(100) }
        tell("window ${ProcessHandle.current().pid()}")
        val stalls = if (System.getenv("VETRO_TOUR_TIMES") == "1") Stalls().apply { start() } else null
        // Steps are lines of a plain file, so the walk can be changed without building.
        File(System.getenv("VETRO_TOUR_STEPS")).readLines().map { it.substringBefore("//").trim() }.filter { it.isNotEmpty() }.forEach { step ->
            val (verb, rest) = (step.split(' ', limit = 2) + "").let { it[0] to it[1] }
            when (verb) {
                "click" -> click(rest.substringBefore(" #"), rest.substringAfter(" #", "0").toInt())
                "point" -> place(rest)?.let { move(it); Thread.sleep(900) } ?: run { missing += rest }
                "wheel" -> wheel(rest.toInt())
                "key" -> key(KeyEvent::class.java.getField("VK_" + rest).getInt(null))
                "wait" -> Thread.sleep(rest.toLong())
                "size" -> rest.split(' ').let { size(it[0].toInt(), it[1].toInt()) }
                "shot" -> shot(rest)
                else -> error("Unknown step: $step")
            }
            stalls?.report(step)
        }
        tell("end")
        assertEquals(emptyList(), missing, "Not found on the screen")
    }
}
