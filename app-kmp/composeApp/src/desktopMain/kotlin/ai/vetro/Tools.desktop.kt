package ai.vetro

import kotlinx.coroutines.*
import kotlinx.serialization.json.*
import java.awt.FileDialog
import androidx.compose.ui.graphics.toComposeImageBitmap
import java.awt.Frame
import java.io.File
import java.net.*
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.time.Duration
import java.util.Base64
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

private const val codeImage = "python@sha256:44cf1793efa7c7a476bb0f2cff81443f4a072c90c1cb127e2924933daa3e8c64"
private const val searchImage = "searxng/searxng@sha256:dd79ab04f65f3a68b5fcf5530b6fb51958b2e1e965c9e771318571e600fcd5f2"
private const val browserImage = "vetro-mind-browser:0.12.2"
private val codec = Base64.getEncoder()
private val artifact = Regex("[a-zA-Z0-9_-][a-zA-Z0-9_.-]{0,90}")

internal actual fun pickToolInput(): ToolInput? {
    val dialog = FileDialog(null as Frame?, "Копия в инструмент · до 256 КБ", FileDialog.LOAD)
    dialog.isVisible = true
    val file = dialog.files.firstOrNull() ?: return null
    require(file.isFile)
    val bytes = file.inputStream().use { it.readNBytes(262145) }
    require(bytes.size <= 262144) { "Файл больше 256 КБ" }
    return ToolInput(file.name, bytes)
}

internal actual fun shotPreview(encoded:String) = runCatching {
    org.jetbrains.skia.Image.makeFromEncoded(Base64.getDecoder().decode(encoded)).toComposeImageBitmap()
}.getOrNull()

internal actual fun exportResult(name:String, encoded:String):Boolean {
    require(artifact.matches(name) && encoded.length <= 360000)
    val dialog=FileDialog(null as Frame?, "Сохранить результат", FileDialog.SAVE)
    dialog.file = name
    dialog.isVisible = true
    val file=dialog.files.firstOrNull() ?: return false
    java.nio.file.Files.write(file.toPath(),Base64.getDecoder().decode(encoded),java.nio.file.StandardOpenOption.CREATE_NEW)
    return true
}

private fun script(name:String) = checkNotNull(ToolKind::class.java.getResourceAsStream("/tools/$name.py"))
    .use { "import base64;exec(base64.b64decode('" + codec.encodeToString(it.readBytes()) + "'))" }

// Only the desktop process has a network connection. No redirects, persistent cookies,
// user credentials, browser headers, proxy, form submissions or cross-origin requests.
internal class PageGate(url:String) {
    private val origin = URI(url)
    private fun port(uri:URI) = if(uri.port!=-1)uri.port else if(uri.scheme=="https")443 else 80
    private val loopback = origin.host in setOf("localhost","127.0.0.1","[::1]")
    private val client=HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(5))
        .proxy(HttpClient.Builder.NO_PROXY).followRedirects(HttpClient.Redirect.NEVER).build()
    private val cache = mutableMapOf<String,JsonObject>()
    private var budget=10*1024*1024
    private var calls=0
    init {
        require(origin.host != null && origin.scheme in listOf("https","http") && origin.rawUserInfo==null &&
            port(origin) in 1..65535) { "Проверьте адрес страницы" }
        require(loopback || origin.scheme=="https") { "Для внешних сайтов требуется HTTPS" }
    }
    fun allowed(uri:URI):Boolean = uri.scheme==origin.scheme && uri.host.equals(origin.host,true) &&
        uri.rawUserInfo==null && port(uri)==port(origin)

    fun fetch(url:String): JsonObject {
        val denied=buildJsonObject {}
        if(++calls>160 || url.length>4096) return denied
        val uri=URI(url)
        if(!allowed(uri)) return denied
        cache[url]?.let { return it }
        if(budget<=0) return denied
        val addresses=InetAddress.getAllByName(origin.host)
        if (!addresses.all {
                if(loopback) it.isLoopbackAddress else !it.isAnyLocalAddress && !it.isSiteLocalAddress &&
                    !it.isLoopbackAddress && !it.isLinkLocalAddress && !it.isMulticastAddress &&
                    (it.address.size!=16 || (it.address[0].toInt() and 0xe0)==0x20) &&
                    !(it.address.size==4 && it.address[0].toInt()==100 && (it.address[1].toInt() and 0xc0)==0x40)
            }) return denied
        val request=HttpRequest.newBuilder(uri).GET().timeout(Duration.ofSeconds(6)).build()
        val resp=client.send(request,HttpResponse.BodyHandlers.ofInputStream())
        return resp.body().use { input ->
            if(resp.statusCode()!=200) return denied
            val bytes=input.readNBytes(minOf(budget,2*1024*1024)+1)
            budget-=bytes.size
            if(budget<0 || bytes.size>2*1024*1024) return denied
            buildJsonObject {
                put("data",codec.encodeToString(bytes))
                put("mime",resp.headers().firstValue("Content-Type").orElse("application/octet-stream"))
            }.also {cache[url]=it}
        }
    }
}

private fun localIndex(query:String,file:ToolInput):ToolResult {
    val words=Regex("""[\p{L}\p{N}_]+""")
    fun terms(text:String)=words.findAll(text.lowercase()).map { it.value }.toSet()
    val target=terms(query)
    require(target.isNotEmpty()) { "Введите слова для поиска" }
    val lines=file.bytes.decodeToString(throwOnInvalidSequence=true).lines()
    val found=lines.mapIndexedNotNull { i,line ->
        val score=terms(line).count {it in target}
        if(score==0) null else score to (i+1)
    }.sortedByDescending {it.first}.take(12)
    return ToolResult(found.joinToString("\n\n") { (_,i) -> file.name+" · "+i+"\n"+lines[i-1].take(600) }
        .ifEmpty { "Совпадений нет" })
}

// Bound the stream before decoding lines, even if a program writes directly to fd 1.
private class BoundedOutput(source: java.io.InputStream): java.io.FilterInputStream(source) {
    private var remaining=2_000_000
    override fun read(b:ByteArray,off:Int,len:Int):Int {
        check(remaining>0) { "Превышен лимит вывода" }
        return super.read(b,off,minOf(len,remaining)).also { if(it>0) remaining-=it }
    }
}

internal actual suspend fun executeTool(call:ToolCall,file:ToolInput?,progress:(String)->Unit): ToolResult {
    call.validate(call.kind)
    if(call.kind==ToolKind.Index) return withContext(Dispatchers.Default){
        localIndex(call.text, requireNotNull(file) {"Выберите текстовый файл"})
    }
    val search=call.kind==ToolKind.Search
    val browser=call.kind==ToolKind.Browser
    require(file==null || (!search && !browser && file.bytes.size<=262144))
    val gate=if(browser) PageGate(call.text) else null
    val name="vetro-tool-"+UUID.randomUUID()
    val cmd=mutableListOf("docker","run","--pull=never","--rm","-i","--name",name,"--log-driver=none",
        "--init","--user=65534:65534","--cap-drop=ALL","--security-opt=no-new-privileges","--read-only",
        "--cpus=1","--pids-limit="+if(browser)"192" else "48",
        "--memory="+if(browser)"1024m" else "256m","--memory-swap="+if(browser)"1024m" else "256m",
        "--network="+if(search)"bridge" else "none","--env","HOME=/tmp",
        "--tmpfs","/tmp:rw,nosuid,nodev,noexec,size="+if(browser)"192m" else "32m")
    listOf("HTTP_PROXY","HTTPS_PROXY","NO_PROXY","FTP_PROXY","ALL_PROXY").forEach {
        cmd.addAll(listOf("--env","$it=","--env",it.lowercase()+"="))
    }
    val payload=when {
        browser -> {
            cmd+=listOf(browserImage,script("browser"))
            buildJsonObject{put("url",call.text);put("clicks",JsonArray(call.clicks.map(::JsonPrimitive)))}.toString()
        }
        search -> {
            cmd+=listOf("--entrypoint","/usr/local/searxng/.venv/bin/python",searchImage,"-B","-c",script("search"))
            call.text
        }
        else -> {
            cmd+=listOf(codeImage,"python","-I","-B","-c",script("code"))
            buildJsonObject{put("kind",call.kind.name);put("text",call.text);file?.let{put("input",codec.encodeToString(it.bytes))}}.toString()
        }
    }
    progress(when{browser->"Проверка 360 и 1440 px";search->"Поиск через SearXNG";else->"Выполнение без сети"})
    return withTimeout(if(browser) 60_000L else 20_000L) {
        suspendCancellableCoroutine { cont ->
            val daemon=java.util.concurrent.atomic.AtomicReference<String>()
            val worker=thread(name=name,isDaemon=true) {
                var process:Process?=null
                try {
                    val endpoint=ProcessBuilder("docker","context","inspect","--format","{{.Endpoints.docker.Host}}").start()
                        .inputStream.bufferedReader().use {it.readText().trim()}
                    require(endpoint.startsWith("unix://") || endpoint.startsWith("npipe://")) {"Нужен локальный Docker"}
                    daemon.set(endpoint)
                    cmd.addAll(1,listOf("--host",endpoint))
                    if(!cont.isActive) return@thread
                    val p=ProcessBuilder(cmd).redirectErrorStream(true).start()
                    process=p
                    val stdin=p.outputStream.bufferedWriter()
                    stdin.write(payload);stdin.newLine();stdin.flush()
                    if(!browser)stdin.close()
                    val reader=BoundedOutput(p.inputStream).bufferedReader()
                    var result:ToolResult?=null
                    while(cont.isActive){
                        val line=reader.readLine() ?: break
                        if(gate!=null && line.startsWith("VETRO_GET ")) {
                            val request=Json.parseToJsonElement(line.substringAfter(' ')).jsonObject
                            val response=runCatching {gate.fetch(request.getValue("url").jsonPrimitive.content)}.getOrNull()
                            stdin.write(response?.toString()?:"{}");stdin.newLine();stdin.flush()
                        }
                        if(line.startsWith("VETRO_RESULT ")) result=Json.decodeFromString<ToolResult>(line.substringAfter(' '))
                    }
                    val output=result
                    check(p.waitFor()==0 && output!=null) {
                        when {search -> "SearXNG не получил ответ. Проверьте сеть и образ поиска."
                              browser -> "Не удалось открыть страницу. Проверьте адрес без перенаправлений, селектор и образ Browser Use."
                              else -> "Песочница недоступна или превышен лимит. Проверьте Docker и образы инструментов."}
                    }
                    require(output.files.size<=4 && output.files.all{artifact.matches(it.key) && it.value.length<=360000})
                    if(cont.isActive) cont.resume(output)
                } catch(e:Exception) {
                    if(cont.isActive)cont.resumeWithException(if(e is java.io.IOException)
                        IllegalStateException("Не удалось связаться с локальным Docker") else e)
                } finally {
                    if(process?.isAlive==true) process.destroyForcibly()
                }
            }
            cont.invokeOnCancellation {
                worker.interrupt()
                thread(isDaemon=true){
                    val endpoint=daemon.get() ?: return@thread
                    runCatching {ProcessBuilder("docker","--host",endpoint,"rm","-f",name).start().waitFor(6,TimeUnit.SECONDS)}
                }
            }
        }
    }
}
