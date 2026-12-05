# Flow

Windows x64 video and audio downloader. Русский · English · 简体中文.

- [Установка и компоненты · Setup and components · 安装与组件](docs/windows-components.md)
- [Third-party notices](Third-Party-Notices.txt)

Use Flow only for media you have permission to download. The Windows application
invokes verified external components in a restricted Windows process. The
installer does not distribute those executables. On first launch, click **Download
and install components**; Flow downloads the pinned releases from their official
publishers and verifies them locally. Manual import remains available offline.

## Build the Windows installer

Use Node.js, the Rust MSVC x64 toolchain, and Visual Studio C++ Build Tools, then:

    npm ci
    mkdir .build
    pwsh -File scripts/package-windows-external.ps1 -ThirdPartyNotices ./Third-Party-Notices.txt -OutputDirectory ./releases/windows -TargetDirectory ./.build

The output is an unsigned Windows x64 installer and its SHA-256 checksum. Install
the Microsoft Edge WebView2 Runtime separately if Windows does not already have it.
