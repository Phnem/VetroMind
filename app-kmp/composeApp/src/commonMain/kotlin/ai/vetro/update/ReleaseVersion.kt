package ai.vetro.update

/**
 * Parses and compares Vetro Mind versions following the `x.y-S` scheme
 * (e.g. `0.2-Alpha`, `v0.3-Alpha`, `0.3-Beta`, `1.0-Stable`, `0.2.1-Alpha`).
 */
data class ReleaseVersion(
    val major: Int,
    val minor: Int,
    val patch: Int,
    val stageRank: Int,
    val stageLabel: String,
    val raw: String,
) : Comparable<ReleaseVersion> {

    val isPrerelease: Boolean get() = stageRank < STAGE_STABLE * 100

    override fun compareTo(other: ReleaseVersion): Int {
        if (major != other.major) return major.compareTo(other.major)
        if (minor != other.minor) return minor.compareTo(other.minor)
        if (patch != other.patch) return patch.compareTo(other.patch)
        return stageRank.compareTo(other.stageRank)
    }

    companion object {
        const val STAGE_ALPHA = 1
        const val STAGE_BETA = 2
        const val STAGE_RC = 3
        const val STAGE_STABLE = 4

        private val PATTERN = Regex(
            """^[vV]?(\d+)\.(\d+)(?:\.(\d+))?(?:[-_. ]?(alpha|beta|rc|stable)(?:\.?(\d+))?)?(_hotfix(\d*))?$""",
            RegexOption.IGNORE_CASE,
        )

        fun parse(raw: String): ReleaseVersion? {
            val m = PATTERN.matchEntire(raw.trim()) ?: return null
            val major = m.groupValues[1].toIntOrNull() ?: return null
            val minor = m.groupValues[2].toIntOrNull() ?: return null
            val patch = m.groupValues[3].toIntOrNull() ?: 0
            val stage = m.groupValues[4].lowercase()
            // "1.0.1-Beta_Hotfix" comes after "1.0.1-Beta" and ranks as "1.0.1-Beta.1", the tag it is published under.
            val hotfix = if (m.groupValues[6].isEmpty()) 0 else m.groupValues[7].toIntOrNull() ?: 1
            val stageNum = (m.groupValues[5].toIntOrNull() ?: 0) + hotfix
            val (rank, label) = when (stage) {
                "alpha" -> (STAGE_ALPHA * 100 + stageNum) to "Alpha"
                "beta" -> (STAGE_BETA * 100 + stageNum) to "Beta"
                "rc" -> (STAGE_RC * 100 + stageNum) to "RC"
                "", "stable" -> (STAGE_STABLE * 100 + hotfix) to "Stable"
                else -> (STAGE_ALPHA * 100) to stage
            }
            return ReleaseVersion(major, minor, patch, rank, label, raw.trim())
        }

        fun isNewer(candidate: String, installed: String): Boolean {
            val c = parse(candidate) ?: return false
            val i = parse(installed) ?: return false
            return c > i
        }

        fun includesPrereleasesByDefault(installed: String): Boolean =
            parse(installed)?.isPrerelease ?: true
    }
}
