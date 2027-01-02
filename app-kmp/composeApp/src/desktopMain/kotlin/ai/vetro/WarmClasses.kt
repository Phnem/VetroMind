package ai.vetro

import java.nio.file.Files
import java.nio.file.Path
import java.util.zip.ZipFile
import kotlin.concurrent.thread
import kotlin.io.path.toPath

/**
 * Loads the code of all screens in the background while the app starts. Java reads and checks a class when it is first
 * needed, so the first opening of every screen used to hold the window for 100-200 ms while hundreds of them came from
 * the disk. Nothing of the classes runs here: their initializers still wait for the first real use.
 *
 * Our own classes are listed from the program itself. Those of the libraries and of Java are in `warm-classes.txt`,
 * written by `tools/warm_classes.py`; a name that is no longer there is skipped.
 */
internal object WarmClasses {
    fun start() {
        thread(name = "warm-libraries", isDaemon = true) {
            load(WarmClasses::class.java.getResourceAsStream("/warm-classes.txt")?.bufferedReader()?.use { it.readLines() }.orEmpty())
        }
        thread(name = "warm-screens", isDaemon = true) { load(runCatching { own() }.getOrDefault(emptyList())) }
    }

    /** How many of [names] could be loaded. */
    fun load(names: List<String>): Int = names.count { name ->
        try {
            // Asking for the constructors makes Java check the class as well, which is half of the work.
            Class.forName(name, false, WarmClasses::class.java.classLoader).declaredConstructors
            true
        } catch (_: Exception) {
            false
        } catch (_: LinkageError) {
            false
        }
    }

    fun own(): List<String> {
        val home = WarmClasses::class.java.protectionDomain.codeSource.location.toURI().toPath()
        val files = if (Files.isDirectory(home)) files(home) else ZipFile(home.toFile()).use { zip -> zip.entries().asSequence().map { it.name }.toList() }
        return files.filter { it.startsWith("ai/vetro/") && it.endsWith(".class") }.map { it.removeSuffix(".class").replace('/', '.') }
    }

    private fun files(home: Path) = Files.walk(home).use { all -> all.map { home.relativize(it).toString().replace('\\', '/') }.toList() }
}
