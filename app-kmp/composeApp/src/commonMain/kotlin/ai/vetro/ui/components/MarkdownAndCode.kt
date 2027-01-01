package ai.vetro.ui.components

import ai.vetro.ui.design.NextMenuItem
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.copyToClipboard
import ai.vetro.saveTextFile
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

object CodeLanguageDetector {
    private class Language(val id: String, val title: String, val extension: String, vararg val aliases: String)

    private val languages = listOf(
        Language("plain", "Текст", "txt", "txt", "text", "plaintext", "log"),
        Language("kotlin", "Kotlin", "kt", "kt", "kts"), Language("java", "Java", "java"),
        Language("python", "Python", "py", "py", "py3", "python3"), Language("rust", "Rust", "rs", "rs"),
        Language("javascript", "JavaScript", "js", "js", "jsx", "mjs", "node"), Language("typescript", "TypeScript", "ts", "ts", "tsx"),
        Language("html", "HTML", "html", "htm", "vue", "svelte"), Language("css", "CSS", "css", "scss", "less"), Language("xml", "XML", "xml", "svg"),
        Language("json", "JSON", "json", "json5", "jsonc"), Language("yaml", "YAML", "yaml", "yml"), Language("toml", "TOML", "toml", "ini"),
        Language("sql", "SQL", "sql", "sqlite", "postgresql", "mysql"), Language("bash", "Bash", "sh", "sh", "zsh", "shell", "console"),
        Language("powershell", "PowerShell", "ps1", "ps1", "pwsh"), Language("cpp", "C/C++", "cpp", "c", "c++", "cc", "cxx", "h", "hpp"),
        Language("csharp", "C#", "cs", "cs", "c#"), Language("go", "Go", "go", "golang"), Language("php", "PHP", "php"),
        Language("ruby", "Ruby", "rb", "rb"), Language("swift", "Swift", "swift"), Language("dockerfile", "Dockerfile", "dockerfile", "docker"),
        Language("diff", "Изменения", "diff", "patch"), Language("markdown", "Markdown", "md", "md"),
    )
    private val byName = languages.flatMap { l -> (l.aliases.toList() + l.id).map { it to l } }.toMap()

    val supportedLanguages = languages.map { it.id }

    fun normalizeAlias(raw: String?): String? = raw?.trim()?.lowercase()?.substringBefore(' ')?.substringBefore(':')?.let(byName::get)?.id
    fun displayName(lang: String): String = byName[lang]?.title ?: "Код"
    fun fileExtension(lang: String): String = byName[lang]?.extension ?: "txt"

    // Marks that almost only occur in one language, with how much each proves.
    private val marks: List<Triple<String, Int, Regex>> = listOf(
        Triple("diff", 9, Regex("""(?m)^@@ -\d+""")), Triple("html", 9, Regex("""(?i)<!doctype html|<html[\s>]""")),
        Triple("html", 5, Regex("""(?i)</(div|body|head|script|button|section|p|span|a)>""")), Triple("xml", 8, Regex("""^\s*<\?xml|<svg\s""")),
        Triple("php", 9, Regex("""<\?php""")), Triple("bash", 9, Regex("""^#!.*\b(ba|z)?sh\b""")), Triple("python", 9, Regex("""^#!.*\bpython""")),
        Triple("kotlin", 5, Regex("""\bfun\s+[\w<>.]+\s*\(""")), Triple("kotlin", 4, Regex("""@Composable|\bdata class |\bval \w+(: \w+)? =|\bwhen \(""")),
        Triple("rust", 5, Regex("""\bfn\s+\w+\s*[(<]""")), Triple("rust", 4, Regex("""\blet mut |\bimpl\b|-> Result<|println!|\buse \w+::""")),
        Triple("python", 5, Regex("""(?m)^\s*(async )?def \w+\(.*\).*:|^\s*class \w+.*:\s*$""")), Triple("python", 4, Regex("""(?m)^(from \w[\w.]* )?import \w+[\w., ]*$|^if __name__""")),
        Triple("python", 3, Regex("""(?m)^\s*(elif|except|with|for .+ in .+):?.*:$|\bprint\(""")),
        Triple("typescript", 6, Regex("""\binterface \w+ \{|: (string|number|boolean)\b|\btype \w+ =""")),
        Triple("javascript", 4, Regex("""\b(const|let) \w+ = |=>|console\.log|document\.|\bfunction \w*\(""")), Triple("javascript", 3, Regex("""\brequire\(|module\.exports|export default""")),
        Triple("java", 6, Regex("""\bpublic (static |final )*(class|void)|System\.out\.""")), Triple("csharp", 7, Regex("""\busing System|\bnamespace \w+|Console\.Write""")),
        Triple("go", 7, Regex("""(?m)^package \w+$|\bfunc (\(\w+ \*?\w+\) )?\w+\(|:= """)), Triple("cpp", 7, Regex("""#include\s*[<"]|\bstd::|\bint main\(""")),
        Triple("swift", 5, Regex("""\bfunc \w+\(.*\) ->|\bguard let |\bimport SwiftUI""")), Triple("ruby", 6, Regex("""(?m)^\s*(def \w+[^:]*|end)$|\bputs """)),
        Triple("sql", 7, Regex("""(?is)\bselect\b.+\bfrom\b|\b(create table|insert into|alter table)\b""")),
        Triple("powershell", 7, Regex("""[$]env:|\b(Get|Set|New|Remove|Start|Stop)-[A-Z]\w+|\$\w+ = """)),
        Triple("bash", 5, Regex("""(?m)^\s*(sudo|apt|npm|pip|git|cd|mkdir|curl|echo|export|docker) |\bfi$|\$\{?\w+\}?""")),
        Triple("css", 6, Regex("""(?m)^[.#@:\w][^{}\n;]*\{\s*$[^}]*?^\s*[\w-]+:\s*[^;]+;""")), Triple("dockerfile", 8, Regex("""(?m)^FROM \S+[\s\S]*^(RUN|COPY|CMD|WORKDIR) """)),
        Triple("toml", 6, Regex("""(?m)^\[[\w.-]+]\s*$[\s\S]*?^\w[\w.-]* = """)), Triple("yaml", 4, Regex("""(?m)^[\w-]+:\s*$\n\s+(- )?[\w-]+:?""")),
    )

    /** A declared language wins. Otherwise the marks vote over the first few kilobytes, so a huge block costs nothing extra. */
    fun identify(infoString: String?, code: String): String {
        normalizeAlias(infoString)?.let { return it }
        val text = code.trim().take(4000)
        if (text.length < 18) return "plain"
        if (text[0] in "{[" && Regex(""""\s*:|^\[\s*[\d"\[{]""").containsMatchIn(text) && code.trimEnd().last() in "}]") return "json"
        val votes = HashMap<String, Int>()
        for ((id, weight, mark) in marks) if (mark.containsMatchIn(text)) votes.merge(id, weight, Int::plus)
        return votes.maxByOrNull { it.value }?.takeIf { it.value >= 4 }?.key ?: "plain"
    }
}

object VetroSyntaxHighlighter {
    private fun words(text: String) = text.split(' ').toSet()
    private val clike = words("if else for while do switch case break continue return new class public private protected static final void int long float double bool boolean char const struct enum try catch finally throw this super null true false import using namespace template typename auto unsigned sizeof virtual override abstract extends implements interface package string var async await readonly")
    private val keywords = mapOf(
        "kotlin" to words("fun val var class data sealed interface object return if else when for while do import package suspend private public internal protected override open abstract companion null true false in is as by lateinit inline operator this super try catch finally throw"),
        "rust" to words("fn let mut pub struct enum impl trait match if else for while loop use mod async await return where const static move ref self Self crate super dyn unsafe type in as true false Some None Ok Err"),
        "python" to words("def class return if elif else for while import from as with try except finally raise async await yield True False None lambda in not and or is pass break continue global nonlocal assert del self"),
        "javascript" to words("function const let var return if else for while do switch case break continue class extends import export default from async await new try catch finally throw typeof instanceof in of this super true false null undefined yield delete void"),
        "sql" to words("SELECT FROM WHERE INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX JOIN LEFT RIGHT INNER OUTER FULL ON ORDER BY GROUP HAVING LIMIT OFFSET AND OR NOT NULL PRIMARY KEY FOREIGN REFERENCES AS DISTINCT UNION CASE WHEN THEN ELSE END IN IS LIKE BETWEEN EXISTS DEFAULT UNIQUE INTEGER TEXT REAL"),
        "bash" to words("if then else elif fi for while do done case esac in function return export local echo cd source sudo exit set unset"),
        "powershell" to words("if else elseif foreach for while do switch function param return try catch finally throw in begin process end"),
        "go" to words("package import func var const type struct interface map chan go defer return if else for range switch case break continue select nil true false string int error bool"),
        "php" to words("function class public private protected static return if else elseif foreach for while echo new use namespace null true false array"),
        "ruby" to words("def end class module if elsif else unless while do return yield begin rescue ensure nil true false self require puts"),
        "swift" to words("func let var class struct enum protocol extension import return if else guard switch case for while in self nil true false init private public static some async await throws try"),
        "css" to emptySet(), "json" to words("true false null"), "yaml" to words("true false null yes no"), "toml" to words("true false"),
        "dockerfile" to words("FROM RUN COPY ADD CMD ENTRYPOINT WORKDIR ENV EXPOSE ARG LABEL USER VOLUME AS"),
    ).let { it + ("typescript" to it.getValue("javascript") + words("interface type enum implements readonly string number boolean any unknown never namespace declare keyof as private public protected")) }
    private val hashComments = setOf("python", "bash", "yaml", "toml", "ruby", "powershell", "dockerfile")
    private val slashComments = setOf("kotlin", "java", "rust", "javascript", "typescript", "cpp", "csharp", "go", "php", "swift", "css")
    private val token = Regex(
        """(//[^\n]*|/\*[\s\S]*?\*/|--[^\n]*|#[^\n]*|<!--[\s\S]*?-->|\"{3}[\s\S]*?\"{3}|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`|\b\d[\d_]*(?:\.\d+)?\w*\b|[A-Za-z_][A-Za-z0-9_]*)""",
    )
    private val tag = Regex("""(<!--[\s\S]*?-->)|(</?)([A-Za-z][\w:-]*)|([A-Za-z_:@][\w:.-]*)(=)("[^"]*"|'[^']*')""")
    private val cssName = Regex("""(/\*[\s\S]*?\*/)|([\w-]+)(?=\s*:[^{}\n]*[;\n}])|(#[0-9a-fA-F]{3,8}\b|\b\d[\d.]*(?:px|em|rem|%|s|ms|vh|vw|fr|deg)?)|("[^"\n]*"|'[^'\n]*')|(@[\w-]+)""")

    /** Colouring is linear, but a whole bundle pasted into the chat is still left plain so scrolling stays smooth. */
    private const val MAX = 60_000

    fun highlight(code: String, lang: String, colors: VetroColors): AnnotatedString {
        if (lang == "plain" || lang == "markdown" || code.length > MAX) return AnnotatedString(code)
        return buildAnnotatedString {
            append(code)
            fun paint(range: IntRange, color: Color, weight: FontWeight? = null) {
                if (!range.isEmpty()) addStyle(SpanStyle(color = color, fontWeight = weight), range.first, range.last + 1)
            }
            if (lang == "html" || lang == "xml") {
                for (m in tag.findAll(code)) {
                    m.groups[1]?.let { paint(it.range, colors.codeComment) }
                    m.groups[3]?.let { paint(it.range, colors.codeKeyword) }
                    m.groups[4]?.let { paint(it.range, colors.codeType) }
                    m.groups[6]?.let { paint(it.range, colors.codeString) }
                }
                return@buildAnnotatedString
            }
            if (lang == "css") {
                for (m in cssName.findAll(code)) {
                    val color = when {
                        m.groups[1] != null -> colors.codeComment
                        m.groups[2] != null -> colors.codeType
                        m.groups[3] != null -> colors.codeNumber
                        m.groups[4] != null -> colors.codeString
                        else -> colors.codeKeyword
                    }
                    paint(m.range, color)
                }
                return@buildAnnotatedString
            }
            val known = keywords[lang] ?: clike
            var from = 0
            while (true) {
                val m = token.find(code, from) ?: break
                val text = m.value
                from = m.range.last + 1
                when {
                    text.startsWith("//") || text.startsWith("/*") -> if (lang in slashComments) paint(m.range, colors.codeComment) else from = m.range.first + 1
                    text.startsWith("--") -> if (lang == "sql") paint(m.range, colors.codeComment) else from = m.range.first + 1
                    text.startsWith("#") -> if (lang in hashComments) paint(m.range, colors.codeComment) else from = m.range.first + 1
                    text.startsWith("<!--") -> from = m.range.first + 1
                    text[0] in "\"'`" -> if (lang in setOf("json", "yaml") && code.getOrNull(from) == ':') paint(m.range, colors.codeType) else paint(m.range, colors.codeString)
                    text[0].isDigit() -> paint(m.range, colors.codeNumber)
                    text in known || lang == "sql" && text.uppercase() in known -> paint(m.range, colors.codeKeyword, FontWeight.Medium)
                    (lang == "yaml" || lang == "toml") && code.getOrNull(from) == ':' -> paint(m.range, colors.codeType)
                    code.getOrNull(from) == '(' -> paint(m.range, colors.codeFunction)
                    text[0].isUpperCase() && text.any { it.isLowerCase() } -> paint(m.range, colors.codeType)
                }
            }
        }
    }
}

private const val FOLD = 22

/** Code with its language on top. Long blocks fold, changes are drawn as a diff, pages can be looked at right here. */
@Composable
fun VetroCodeBlockCard(infoLang: String?, code: String, closed: Boolean = true) {
    val c = LocalVetroColors.current
    // While the text is still arriving the vote is repeated only now and then.
    val detected = remember(infoLang, if (closed) code else code.length / 200) { CodeLanguageDetector.identify(infoLang, code) }
    var chosen by remember { mutableStateOf<String?>(null) }
    val lang = chosen ?: detected
    var menu by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(notice) { if (notice != null) { kotlinx.coroutines.delay(1600); notice = null } }
    val lines = remember(code) { code.count { it == '\n' } + 1 }
    var open by remember { mutableStateOf(false) }
    val folded = closed && !open && lines > FOLD + 4
    val page = remember(closed, lang, code) { if (closed) pageOf(infoLang, lang, code) else null }
    var preview by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(16.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(c.codeBackground)) {
        Row(Modifier.fillMaxWidth().background(c.inset).padding(start = 6.dp, end = 4.dp, top = 3.dp, bottom = 3.dp), verticalAlignment = Alignment.CenterVertically) {
            Box {
                Row(Modifier.vetroClickable(CircleShape, hoverColor = c.fillHover, pressColor = c.fillPressed) { menu = true }.heightIn(min = 34.dp).padding(horizontal = 9.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(4.dp)) {
                    Text(CodeLanguageDetector.displayName(lang), color = c.textSecondary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium)
                    Icon(MindIcons.Down, "Выбрать язык", Modifier.size(11.dp), tint = c.textMuted)
                }
                VetroMenu(menu, { menu = false }, Modifier.heightIn(max = 340.dp)) {
                    CodeLanguageDetector.supportedLanguages.forEach { id ->
                        if (isNext) NextMenuItem(CodeLanguageDetector.displayName(id), null, { chosen = id; menu = false }, lit = id == lang)
                        else DropdownMenuItem({ Text(CodeLanguageDetector.displayName(id), color = if (id == lang) c.accentText else c.textPrimary) }, { chosen = id; menu = false })
                    }
                }
            }
            Spacer(Modifier.weight(1f))
            if (notice != null) Text(notice.orEmpty(), color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(end = 4.dp))
            if (page != null) VetroIconAction(if (preview) MindIcons.Code else Icons.Outlined.Visibility, if (preview) "Показать код" else "Просмотр", { preview = !preview }, size = 36.dp, iconSize = 17.dp, shape = CircleShape)
            VetroIconAction(MindIcons.Download, "Сохранить в файл", {
                if (saveTextFile("snippet." + CodeLanguageDetector.fileExtension(lang), code)) notice = "Сохранено"
            }, size = 36.dp, iconSize = 16.dp, shape = CircleShape)
            VetroIconAction(MindIcons.Copy, "Копировать код", { copyToClipboard(code); notice = "Скопировано" }, size = 36.dp, iconSize = 16.dp, shape = CircleShape)
        }
        if (preview && page != null) HtmlPreview(page)
        else if (lang == "diff") DiffLines(code, if (folded) FOLD else Int.MAX_VALUE)
        else {
            val shown = remember(code, folded) { if (folded) code.lineSequence().take(FOLD).joinToString("\n") else code }
            val painted = remember(shown, lang, c.isDark) { VetroSyntaxHighlighter.highlight(shown, lang, c) }
            Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 15.dp, vertical = 12.dp)) {
                SelectionContainer { Text(painted, fontFamily = FontFamily.Monospace, fontSize = 13.sp, lineHeight = 19.5.sp, color = c.textPrimary, softWrap = false) }
            }
        }
        if (!preview && closed && lines > FOLD + 4) Text(
            if (open) "Свернуть" else "Показать все строки: $lines", color = c.accentText, fontSize = 13.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(0.dp), hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = 1f) { open = !open }
                .padding(horizontal = 15.dp, vertical = 11.dp),
        )
    }
}

/** A page the sandbox can show: HTML and SVG as they are, a single React component with the libraries it expects. */
internal fun pageOf(info: String?, lang: String, code: String): String? {
    if (lang == "html" && '<' in code) return code
    if (lang == "xml" && "<svg" in code) return "<!doctype html><body style=\"margin:0;display:grid;place-items:center;min-height:100vh\">$code"
    val jsx = info?.trim()?.lowercase() in setOf("jsx", "tsx", "react") || lang in setOf("javascript", "typescript") && "return (" in code && Regex("""<[A-Za-z][^>]*>""").containsMatchIn(code) && "useState" in code
    if (!jsx || "</script" in code) return null
    val name = Regex("""export default (?:function )?([A-Z]\w*)""").find(code)?.groupValues?.get(1)
        ?: Regex("""(?:function|const) ([A-Z]\w*)""").findAll(code).lastOrNull()?.groupValues?.get(1) ?: return null
    val hooks = Regex("""import\s+(?:React\s*,?\s*)?(?:\{([^}]*)\})?\s*from\s*['"]react['"];?""")
    val body = code.replace(hooks) { m -> m.groupValues[1].takeIf { it.isNotBlank() }?.let { "const {${it.replace(" as ", ": ")}} = React;" }.orEmpty() }
        .replace(Regex("""(?m)^\s*import .*$"""), "").replace(Regex("""export default (?=function|class)"""), "").replace(Regex("""(?m)^\s*export default \w+;?\s*$"""), "").replace(Regex("""(?m)^export """), "")
    return """<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div>
<script src="https://unpkg.com/react@18/umd/react.production.min.js"></script><script src="https://unpkg.com/react-dom@18/umd/react-dom.production.min.js"></script>
<script src="https://unpkg.com/@babel/standalone@7/babel.min.js"></script><script type="text/babel" data-presets="react,typescript" data-type="module">
$body
ReactDOM.createRoot(document.getElementById("root")).render(<$name />);
</script>"""
}

/** Added and removed lines of a unified diff. The sign stays, so colour is never the only cue. */
@Composable
internal fun DiffLines(diff: String, limit: Int = Int.MAX_VALUE) {
    val c = LocalVetroColors.current
    val lines = remember(diff, limit) { diff.lineSequence().filterNot { it.startsWith("+++") || it.startsWith("---") || it.startsWith("index ") || it.startsWith("diff ") }.take(limit).toList() }
    Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
        Column(Modifier.width(IntrinsicSize.Max).widthIn(min = 260.dp).padding(vertical = 6.dp)) {
            lines.forEach { line ->
                val (fill, ink) = when {
                    line.startsWith("@@") -> Color.Transparent to c.textMuted
                    line.startsWith("+") -> c.successSurface to c.onSuccess
                    line.startsWith("-") -> c.dangerSurface to c.onDanger
                    else -> Color.Transparent to c.textSecondary
                }
                Text(line.ifEmpty { " " }, color = ink, fontFamily = FontFamily.Monospace, fontSize = 12.5.sp, lineHeight = 19.sp, softWrap = false,
                    modifier = Modifier.fillMaxWidth().background(fill).padding(horizontal = 14.dp))
            }
        }
    }
}
