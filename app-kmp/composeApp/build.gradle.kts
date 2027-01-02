import java.util.Properties
import org.jetbrains.compose.desktop.application.dsl.TargetFormat
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.kotlinMultiplatform)
    alias(libs.plugins.androidApplication)
    alias(libs.plugins.composeMultiplatform)
    alias(libs.plugins.composeCompiler)
    alias(libs.plugins.kotlinSerialization)
}

kotlin {
    androidTarget {
        compilerOptions {
            jvmTarget.set(JvmTarget.JVM_17)
        }
    }

    jvm("desktop") {
        compilerOptions {
            jvmTarget.set(JvmTarget.JVM_17)
            // Plain classes instead of ones that Java makes on the first call: WarmClasses can load them ahead.
            freeCompilerArgs.addAll("-Xlambdas=class", "-Xsam-conversions=class", "-Xstring-concat=inline")
        }
    }

    sourceSets {
        val desktopMain by getting

        commonMain.dependencies {
            implementation(compose.runtime)
            implementation(compose.foundation)
            implementation(compose.material3)
            implementation(compose.ui)
            implementation(compose.materialIconsExtended)
            implementation(libs.kotlinx.coroutines.core)
            implementation(libs.kotlinx.serialization.json)
            implementation(libs.ktor.client.core)
            implementation(libs.ktor.client.cio)
            implementation(libs.ktor.client.content.negotiation)
            implementation(libs.ktor.serialization.kotlinx.json)
            implementation(libs.zxing.core)
            implementation(libs.okhttp)
        }

        desktopMain.dependencies {
            implementation(compose.desktop.currentOs)
            implementation(libs.kotlinx.coroutines.swing)
            implementation("net.java.dev.jna:jna:5.6.0") // title bar colour
        }

        androidMain.dependencies {
            implementation(libs.androidx.activity.compose)
            implementation(libs.androidx.core.ktx)
            implementation(libs.kyant.backdrop)
            implementation(libs.androidx.camera.core)
            implementation(libs.androidx.camera.camera2)
            implementation(libs.androidx.camera.lifecycle)
            implementation(libs.androidx.camera.view)
        }

        commonTest.dependencies {
            implementation(kotlin("test"))
        }
    }
}

android {
    namespace = "ai.vetro.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "ai.vetro.mind"
        minSdk = 26
        targetSdk = 35
        versionCode = 28
        versionName = "1.2.2-Alpha"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    val keystorePropsFile = rootProject.file("keystore.properties")
    signingConfigs {
        create("release") {
            if (keystorePropsFile.isFile) {
                val props = Properties().apply { keystorePropsFile.inputStream().use { load(it) } }
                storeFile = rootProject.file(props.getProperty("storeFile"))
                storePassword = props.getProperty("storePassword")
                keyAlias = props.getProperty("keyAlias")
                keyPassword = props.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        getByName("debug") {
            // Side by side with the signed release on a test phone: a debug build can't update it.
            applicationIdSuffix = ".debug"
        }
        getByName("release") {
            isMinifyEnabled = false
            if (keystorePropsFile.isFile) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

compose.desktop {
    application {
        mainClass = "ai.vetro.MainKt"

        nativeDistributions {
            targetFormats(TargetFormat.Msi, TargetFormat.Deb, TargetFormat.Dmg)
            appResourcesRootDir.set(layout.buildDirectory.dir("desktopHost"))
            modules("jdk.unsupported", "jdk.crypto.ec", "java.net.http")
            packageName = "Vetro Mind"
            packageVersion = "1.0.5"
            vendor = "Vetro"
            description = "Vetro Mind — Local & Hybrid AI Workspace"
            windows {
                iconFile.set(project.file("icons/vetro-mind.ico"))
                perUserInstall = false
                dirChooser = true
                menu = true
                menuGroup = "Vetro Mind"
                shortcut = true
                upgradeUuid = "9f6a4b1e-3c7d-4a82-9e15-0b4f2d8c7a21"
                msiPackageVersion = "1.2.2"
            }
            linux {
                iconFile.set(project.file("icons/vetro-mind.png"))
                packageName = "vetro-mind"
                debMaintainer = "Vetro"
                appCategory = "Utility"
            }
            macOS {
                iconFile.set(project.file("icons/vetro-mind.icns"))
                bundleID = "ai.vetro.mind"
                infoPlist {
                    extraKeysRawXml = """
                        <key>NSMicrophoneUsageDescription</key>
                        <string>Vetro Mind records dictation and sends it to your connected PC to prepare a draft.</string>
                    """.trimIndent()
                }
                dmgPackageVersion = "1.2.2"
            }
        }
    }
}

// Build the development binary without starting it. The device role decides
// whether Desktop needs a local process.
val coreDir = rootProject.projectDir.resolve("../core-daemon").canonicalFile
val hostName = if (System.getProperty("os.name").startsWith("Windows")) "vetro-hostd.exe" else "vetro-hostd"
val debugHost = coreDir.resolve("target/debug/$hostName")
val buildLocalHost by tasks.registering(Exec::class) {
    workingDir(coreDir)
    commandLine("cargo", "build", "--locked", "-j", "1")
    inputs.files(coreDir.resolve("src"), coreDir.resolve("Cargo.toml"), coreDir.resolve("Cargo.lock"))
    outputs.file(debugHost)
}
// The tunnel a desktop client reaches its host through.
val tunnelDir = rootProject.projectDir.resolve("../tunnel").canonicalFile
val tunnelLibrary = tunnelDir.resolve("target/release/" + System.mapLibraryName("vetro_tunnel"))
val buildDesktopTunnel by tasks.registering(Exec::class) {
    workingDir(tunnelDir)
    commandLine("cargo", "build", "--release", "--locked", "-j", "1")
    inputs.files(tunnelDir.resolve("src"), tunnelDir.resolve("Cargo.toml"), tunnelDir.resolve("Cargo.lock"))
    outputs.file(tunnelLibrary)
}
val stageDesktopHost by tasks.registering(Sync::class) {
    dependsOn(buildDesktopTunnel)
    from(tunnelLibrary)
    val supplied = providers.environmentVariable("VETRO_HOSTD").orNull
    if (supplied.isNullOrBlank()) {
        dependsOn(buildLocalHost)
        from(debugHost)
    } else {
        from(file(supplied)) { rename { hostName } }
    }
    // The silent updater's launcher, built next to the host. Windows only: nothing else uses it yet.
    if (System.getProperty("os.name").startsWith("Windows")) {
        from(if (supplied.isNullOrBlank()) debugHost.resolveSibling("vetro-launcher.exe") else file(supplied).resolveSibling("vetro-launcher.exe"))
    }
    filePermissions { unix("755") }
    into(layout.buildDirectory.dir("desktopHost/common"))
    doLast { check(destinationDir.resolve(hostName).isFile) { "Missing $hostName" } }
}
tasks.matching { it.name == "prepareAppResources" }.configureEach {
    dependsOn(stageDesktopHost)
}
// The Compose plugin does not track the bundled host, so a new one would leave the old installer in place.
tasks.matching { it.name in setOf("createDistributable", "packageMsi", "packageDeb", "packageDmg") }.configureEach {
    inputs.files(stageDesktopHost)
}
tasks.withType<Test>().configureEach {
    if (name == "desktopTest") {
        dependsOn(buildLocalHost)
        systemProperty("vetro.test.host", debugHost.absolutePath)
    }
}
