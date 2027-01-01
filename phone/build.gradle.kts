plugins {
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
    id("org.jetbrains.kotlin.plugin.parcelize") version "2.5.0" apply false
}

// Nothing is built into the tree: `build-phone` says where.
val outside = providers.environmentVariable("GYPAETE_PHONE_BUILD")
allprojects {
    layout.buildDirectory = outside.map { layout.projectDirectory.dir("$it/gradle/${project.name}") }
}
