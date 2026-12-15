import java.io.FileInputStream
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val signingPropertiesFile = rootProject.file("keystore.properties")
val signingProperties = Properties().apply {
    if (signingPropertiesFile.isFile) {
        FileInputStream(signingPropertiesFile).use(::load)
    }
}

fun signingValue(propertyName: String, environmentName: String): String? =
    System.getenv(environmentName)?.takeIf { it.isNotBlank() }
        ?: signingProperties.getProperty(propertyName)?.takeIf { it.isNotBlank() }

val releaseStoreFile = signingValue("storeFile", "KOTIER_RELEASE_STORE_FILE")
val releaseStorePassword = signingValue("storePassword", "KOTIER_RELEASE_STORE_PASSWORD")
val releaseKeyAlias = signingValue("keyAlias", "KOTIER_RELEASE_KEY_ALIAS")
val releaseKeyPassword = signingValue("keyPassword", "KOTIER_RELEASE_KEY_PASSWORD")
val hasReleaseSigning = listOf(
    releaseStoreFile,
    releaseStorePassword,
    releaseKeyAlias,
    releaseKeyPassword,
).all { it != null }

val requestedTasks = gradle.startParameter.taskNames.map { it.substringAfterLast(':') }
val requiresReleaseSigning = requestedTasks.any { task ->
    task in setOf("assemble", "build", "bundle") ||
        (task.contains("release", ignoreCase = true) &&
            listOf("assemble", "package", "bundle", "install").any(task::startsWith))
}
if (requiresReleaseSigning && !hasReleaseSigning) {
    throw GradleException(
        "Release signing is not configured. Provide android/keystore.properties or KOTIER_RELEASE_* environment variables."
    )
}

val appVersionProperties = Properties().apply {
    FileInputStream(rootProject.file("version.properties")).use(::load)
}
val appVersionBase = appVersionProperties.getProperty("versionName")
    ?: throw GradleException("android/version.properties must define versionName")
val appVersionBaseCode = appVersionProperties.getProperty("versionCode")?.toIntOrNull()
    ?: throw GradleException("android/version.properties must define a numeric versionCode")
val isCoexistTestBuild = providers.gradleProperty("kotierCoexistTest").orNull == "true"
val devSequence = appVersionProperties.getProperty("devSequence")?.toIntOrNull()
    ?: throw GradleException("android/version.properties must define a numeric devSequence")
if (devSequence < 1) {
    throw GradleException("devSequence in android/version.properties must be a positive integer")
}
val isReleaseVersion = appVersionProperties.getProperty("releaseBuild").toBoolean()
val releaseChannel = appVersionProperties.getProperty("releaseChannel", if (isReleaseVersion) "stable" else "dev")
val betaSequence = appVersionProperties.getProperty("betaSequence", "1").toInt()
require(releaseChannel in setOf("dev", "beta", "stable") && betaSequence > 0) { "Invalid release channel or beta sequence" }
val appVersionCode = if (releaseChannel == "dev") appVersionBaseCode + devSequence - 1 else appVersionBaseCode
val appVersionName = when (releaseChannel) {
    "stable" -> appVersionBase
    "beta" -> "$appVersionBase-beta.$betaSequence"
    else -> "$appVersionBase-dev.$devSequence"
}

base {
    archivesName.set("kotier-v${appVersionName}-${appVersionCode}")
}

android {
    namespace = "com.easytier"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.easytier.app.split"
        minSdk = 26
        targetSdk = 35
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        versionCode = appVersionCode
        versionName = appVersionName
        buildConfigField("boolean", "COEXIST_TEST_BUILD", "false")

        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    composeOptions {
        kotlinCompilerExtensionVersion = "1.5.10"
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildTypes {
        debug {
            if (isCoexistTestBuild) {
                applicationIdSuffix = ".coexisttest.v4247"
                resValue("string", "app_name", "Kotier 共存测试版")
                buildConfigField("boolean", "COEXIST_TEST_BUILD", "true")
            }
        }
        release {
            isMinifyEnabled = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.create("kotierRelease").apply {
                    storeFile = rootProject.file(releaseStoreFile!!)
                    storePassword = releaseStorePassword
                    keyAlias = releaseKeyAlias
                    keyPassword = releaseKeyPassword
                }
            }
        }
    }
}

if (isCoexistTestBuild && releaseChannel == "dev") {
    val advanceDevSequenceTask = tasks.register("advanceCoexistDevSequence") {
        doLast {
            val versionFile = rootProject.file("version.properties")
            val content = versionFile.readText()
            val currentSequence = "devSequence=$devSequence"
            if (!content.lineSequence().any { it.trim() == currentSequence }) {
                throw GradleException("Could not find $currentSequence in android/version.properties")
            }
            val updated = content.replace(currentSequence, "devSequence=${devSequence + 1}")
            versionFile.writeText(updated)
            logger.lifecycle("Next coexist test build will use 4.2.48-dev.${devSequence + 1}")
        }
    }
    tasks.configureEach {
        if (name == "assembleDebug") {
            finalizedBy(advanceDevSequenceTask)
        }
    }
}

dependencies {
    implementation(project(":backend"))

    testImplementation("junit:junit:4.13.2")

    // Compose BOM
    val composeBom = platform("androidx.compose:compose-bom:2024.02.00")
    implementation(composeBom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.activity:activity-compose:1.8.2")
    implementation("androidx.navigation:navigation-compose:2.7.7")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.7.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.7.0")

    // HTTP
    implementation("com.squareup.okhttp3:okhttp:4.12.0")

    // Coroutines
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.0")

    debugImplementation("androidx.compose.ui:ui-tooling")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
