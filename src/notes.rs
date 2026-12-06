use std::path::Path;

enum Place {
    Home(&'static str),
    Absolute(&'static str),
    Name(&'static str),
    Extension(&'static str),
}

use Place::{Absolute, Extension, Home, Name};

const NOTES: &[(Place, &str)] = &[
    (
        Home("Library/Developer/Xcode/DerivedData"),
        "Xcode's build products and indexes. Xcode makes them again when you open and build a project.",
    ),
    (
        Home("Library/Developer/Xcode/Archives"),
        "Apps archived in Xcode, with the symbols that make their crash reports readable. Nothing brings them back.",
    ),
    (
        Home("Library/Developer/Xcode/iOS DeviceSupport"),
        "Debug symbols copied from iPhones and iPads. Xcode copies them again from a connected device.",
    ),
    (
        Home("Library/Developer/CoreSimulator/Devices"),
        "Simulators with their apps and data. Xcode can create new simulators; nothing brings back the data.",
    ),
    (
        Absolute("/Library/Developer/CoreSimulator/Images"),
        "Simulator runtimes. Xcode can download them again.",
    ),
    (
        Absolute("/Library/Developer/CommandLineTools"),
        "Apple's command line tools, such as clang and git. `xcode-select --install` downloads them again.",
    ),
    (
        Absolute("/Applications/Xcode.app"),
        "Xcode. The App Store or Apple's developer website downloads it again.",
    ),
    (
        Home("Library/Android/sdk"),
        "The Android SDK. The SDK Manager in Android Studio downloads its packages again.",
    ),
    (
        Home(".android/avd"),
        "Android emulators with their apps and data. Android Studio can create new ones; nothing brings back the data.",
    ),
    (
        Home("Library/Caches"),
        "Files that apps keep to save time. Apps are expected to make or download them again.",
    ),
    (
        Home("Library/Caches/Homebrew"),
        "Homebrew's downloads. Homebrew downloads them again when it needs them.",
    ),
    (
        Absolute("/opt/homebrew/Cellar"),
        "Software installed by Homebrew. `brew install` installs it again.",
    ),
    (
        Absolute("/usr/local/Cellar"),
        "Software installed by Homebrew. `brew install` installs it again.",
    ),
    (
        Home(".npm"),
        "npm's cache of packages. npm downloads them again when an install needs them.",
    ),
    (
        Home("Library/pnpm/store"),
        "Packages that pnpm shares between projects. pnpm downloads them again when an install needs them.",
    ),
    (
        Home("Library/Caches/Yarn"),
        "Yarn's cache of packages. Yarn downloads them again when an install needs them.",
    ),
    (
        Home(".yarn/berry/cache"),
        "Yarn's cache of packages. `yarn install` in a project downloads the ones it uses again.",
    ),
    (
        Home(".bun/install/cache"),
        "Bun's cache of packages. Bun downloads them again when an install needs them.",
    ),
    (
        Home(".cargo/registry"),
        "Crates that Cargo downloaded. Cargo downloads them again when a build needs them.",
    ),
    (
        Home(".rustup/toolchains"),
        "Rust toolchains. `rustup toolchain install` downloads them again.",
    ),
    (
        Home(".gradle/caches"),
        "Gradle's downloads and build results. Gradle downloads or makes them again in the next build.",
    ),
    (
        Home(".m2/repository"),
        "Maven's local repository. Maven downloads published artifacts again; ones installed from this Mac must be built again.",
    ),
    (
        Home("Library/Caches/pip"),
        "pip's cache of packages. pip downloads or builds them again when an install needs them.",
    ),
    (
        Home(".cache/uv"),
        "uv's cache of packages. uv downloads or builds them again when an install needs them.",
    ),
    (
        Home("go/pkg/mod"),
        "Go modules. Go downloads them again when a build needs them.",
    ),
    (
        Home(".cache/huggingface/hub"),
        "Models and datasets from Hugging Face. They can be downloaded again while they are published there.",
    ),
    (
        Home(".ollama/models"),
        "Ollama's models. `ollama pull` downloads published ones again; ones created on this Mac must be created again.",
    ),
    (
        Home("Library/Containers/com.docker.docker"),
        "Docker Desktop's images, containers and volumes. Images can be pulled or built again; nothing brings back the data in volumes.",
    ),
    (
        Home("Library/Application Support/MobileSync/Backup"),
        "Backups of iPhones and iPads. A device can make a new backup of what is on it now; nothing brings back an old one.",
    ),
    (
        Home("Library/Mail"),
        "Mail's messages and attachments. Mail downloads again what is still on the server; nothing brings back mailboxes kept only on this Mac.",
    ),
    (
        Home("Library/Messages/Attachments"),
        "Photos, videos and files from Messages. Without Messages in iCloud, nothing on this Mac brings them back.",
    ),
    (
        Home("Library/Mobile Documents"),
        "iCloud Drive. What is deleted here is deleted on all your devices; iCloud.com can recover deleted files for up to 30 days.",
    ),
    (
        Home(".Trash"),
        "The Trash. Its items take space until it is emptied; after that, nothing brings them back.",
    ),
    (
        Extension("photoslibrary"),
        "A Photos library, with its originals, edits and albums. Without iCloud Photos, nothing brings them back.",
    ),
    (
        Name("node_modules"),
        "Packages that JavaScript code uses. In a project, installing its dependencies brings them back.",
    ),
];

/// One fact about a well-known folder: what it is, and what brings it back if anything does.
///
/// `path` and `home` are absolute and spelled the same way. The disk is not read.
pub fn note(path: &Path, home: &Path) -> Option<&'static str> {
    NOTES
        .iter()
        .find(|(place, _)| match place {
            Home(below) => path.strip_prefix(home).is_ok_and(|p| p == Path::new(below)),
            Absolute(place) => path == Path::new(place),
            Name(name) => path.file_name().is_some_and(|n| n == *name),
            Extension(extension) => path.extension().is_some_and(|e| e == *extension),
        })
        .map(|(_, note)| *note)
}
