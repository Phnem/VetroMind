package ai.vetro.update

import ai.vetro.PlatformKind
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.security.KeyFactory
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class SilentUpdateTest {
    private val dir: File = Files.createTempDirectory("vetro-silent").toFile()
    private val root = File(dir, "app")
    private val spawned = mutableListOf<List<String>>()

    @AfterTest
    fun cleanUp() {
        dir.deleteRecursively()
    }

    private fun file(path: String, text: String) = File(dir, path).apply {
        parentFile.mkdirs()
        writeText(text)
    }

    private fun zip(name: String, vararg entries: Pair<String, String>) = File(dir, name).also { zip ->
        ZipOutputStream(zip.outputStream()).use { out ->
            entries.forEach { (path, text) ->
                out.putNextEntry(ZipEntry(path))
                out.write(text.toByteArray())
            }
        }
    }

    private fun install(self: File, version: String = "0.8.4-Alpha", startedByLauncher: Boolean = false) = SilentInstall(
        root = root,
        self = self,
        launcherSource = file("resources/${SilentInstall.LAUNCHER}", "launcher"),
        version = version,
        startedByLauncher = startedByLauncher,
        spawn = { spawned += it },
    )

    private fun release() = zip("next.zip", SilentInstall.APP to "new", "app/core.jar" to "jar")

    @Test
    fun aStagedVersionIsPickedUpByTheInstalledProgram() {
        val installed = file("Program Files/${SilentInstall.APP}", "old")
        val update = install(installed)

        val program = update.stage(release(), "v0.8.5-Alpha")

        assertEquals("new", program.readText())
        assertEquals("jar", File(program.parentFile, "app/core.jar").readText())
        assertEquals("launcher", File(root, SilentInstall.LAUNCHER).readText())
        assertEquals("0.8.5-Alpha", update.pointer().pending)
        assertEquals(installed.absolutePath, update.pointer().fallback)
        assertEquals(program, update.staged("v0.8.5-Alpha"))
        assertNull(update.staged("v0.8.6-Alpha"))
        assertTrue(update.handOff(listOf("--hidden")))
        assertEquals(listOf(File(root, SilentInstall.LAUNCHER).absolutePath, "--hidden"), spawned.single())
    }

    @Test
    fun aProgramThatIsNewerThanWhatIsStagedRunsItself() {
        val installed = file("Program Files/${SilentInstall.APP}", "newest")
        install(installed).stage(release(), "v0.8.5-Alpha")

        assertFalse(install(installed, version = "0.8.5-Alpha").handOff(emptyList()))
        assertFalse(install(installed, version = "0.9-Alpha").handOff(emptyList()))
        assertTrue(spawned.isEmpty())
    }

    @Test
    fun underTheLauncherARestartIsAnExitCodeAndTheVersionReportsItself() {
        val running = file("app/versions/0.8.4-Alpha/${SilentInstall.APP}", "running")
        val update = install(running, startedByLauncher = true)
        assertNull(update.restart(hidden = false))

        update.stage(release(), "v0.8.5-Alpha")
        update.markHealthy()

        assertFalse(update.handOff(emptyList()))
        assertEquals(SilentInstall.RESTART_CODE, update.restart(hidden = true))
        assertTrue(update.pointer().hidden)
        assertTrue(spawned.isEmpty())
        assertTrue(File(running.parentFile, "healthy").isFile)
        assertEquals("running", running.readText())
    }

    @Test
    fun aPackageCannotWriteOutsideItsVersion() {
        val update = install(file("Program Files/${SilentInstall.APP}", "old"))
        val hostile = zip("hostile.zip", SilentInstall.APP to "new", "../../escaped.txt" to "out")

        assertFailsWith<IOException> { update.stage(hostile, "v0.8.5-Alpha") }

        assertFalse(File(root, "escaped.txt").exists())
        assertNull(update.pointer().pending)
    }

    @Test
    fun theSignatureToolAndTheAppAgreeAndTheTagIsSigned() {
        val key = File(dir, "signing.key")
        val tool = File("../../tools/SignUpdate.java").canonicalPath
        fun run(vararg args: String): String {
            val java = File(System.getProperty("java.home"), "bin/java").absolutePath
            val process = ProcessBuilder(listOf(java, tool) + args).redirectErrorStream(true).start()
            val out = process.inputStream.bufferedReader().readText()
            assertEquals(0, process.waitFor(), out)
            return out.trim()
        }
        val publicKey = run("keygen", key.absolutePath)
        val spec = X509EncodedKeySpec(Base64.getDecoder().decode(publicKey.lines().last()))
        val public = KeyFactory.getInstance("EC").generatePublic(spec)
        val signed = release()
        run("sign", key.absolutePath, "v0.8.5-Alpha", signed.absolutePath)
        val signature = File(signed.path + ".sig").readText()

        assertTrue(UpdateSignature.matches(signed, "v0.8.5-Alpha", signature, public))
        // An old package offered again as a newer version.
        assertFalse(UpdateSignature.matches(signed, "v0.9-Alpha", signature, public))
        // Signed, but not with the publisher's key.
        assertFalse(UpdateSignature.matches(signed, "v0.8.5-Alpha", signature))
        signed.appendText("x")
        assertFalse(UpdateSignature.matches(signed, "v0.8.5-Alpha", signature, public))
    }

    @Test
    fun theSignedPackageIsTakenOnlyWithItsSignatureAndOnlyWhereItCanBePutInPlace() {
        fun asset(name: String) = """{"name":"$name","browser_download_url":"https://example.test/$name","size":1}"""
        fun release(vararg names: String) =
            """[{"tag_name":"v0.8.5-Alpha","assets":[${names.joinToString(",") { asset(it) }}]}]"""
        fun pick(json: String, silent: Boolean) =
            GithubReleaseFetcher().selectBestRelease(json, PlatformKind.Windows, includePrereleases = true, silent = silent)!!
        val full = release("v-windows.msi", "v-windows-app.zip", "v-windows-app.zip.sig")

        val silent = pick(full, silent = true)
        assertEquals("v-windows-app.zip", silent.assetName)
        assertEquals("https://example.test/v-windows-app.zip.sig", silent.signatureUrl)
        assertEquals("v-windows.msi", pick(full, silent = false).assetName)
        val unsigned = pick(release("v-windows.msi", "v-windows-app.zip"), silent = true)
        assertEquals("v-windows.msi", unsigned.assetName)
        assertFalse(unsigned.silent)
    }
}
