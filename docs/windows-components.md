# Flow 2.1.1 · Windows x64

## Русский
Flow сохраняет разрешённое к скачиванию видео и аудио. В этой версии загрузчик запускается с ограниченным доступом Windows к личным файлам; VPN не нужно отключать для Flow. Установщик не подписан и не включает сторонние движки. Требуется Windows 11 x64 с Microsoft Edge WebView2 Runtime.

При первом запуске нажмите **Скачать и установить компоненты**. Flow скачает около 101 МБ с официальных страниц, проверит файлы и подключит их. Если онлайн-установка недоступна, можно подключить компоненты вручную:

Скачайте версии ниже у разработчиков. Распакуйте архивы и соберите в одной папке четыре файла: `yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, `deno.exe`. В Flow нажмите **Подключить компоненты** и выберите эту папку. Flow проверит SHA-256 всех файлов и скопирует их в свой профиль, не изменяя оригиналы. Если на публичной странице есть SHA-256 установщика, сверьте его перед запуском. Скачивайте только то, на что у вас есть разрешение. После паузы загрузка файла начнётся заново.

## English
Flow saves video and audio you have permission to download. The downloader runs with restricted Windows access to personal files; Flow does not require disabling your VPN. The installer is unsigned and does not bundle third-party engines. Requires Windows 11 x64 with the Microsoft Edge WebView2 Runtime.

On first launch, click **Download and install components**. Flow fetches about 101 MB from the publishers, checks the files and connects them. If online setup is unavailable, you can import them manually:

Obtain the exact versions below from the original publishers. Extract the archives and put `yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, and `deno.exe` in one folder. In Flow, select **Connect components** and choose that folder. Flow checks all four SHA-256 hashes and copies the files into its profile without changing the originals. Compare the installer SHA-256 with the value published on the release page before running it. A paused file download restarts from the beginning when resumed.

## 简体中文
Flow 可保存您有权下载的视频和音频。下载器对个人文件的访问受 Windows 限制，无需为 Flow 关闭 VPN。安装程序未签名，不附带第三方组件。需要 Windows 11 x64 和 Microsoft Edge WebView2 Runtime。

首次启动时，点击 **下载并安装组件**。Flow 将从官方发布方下载约 101 MB 的文件，并进行验证和安装。如果无法在线安装，也可以手动连接：请从原发布方获取下方指定版本。解压后，把 `yt-dlp.exe`、`ffmpeg.exe`、`ffprobe.exe` 和 `deno.exe` 放入同一文件夹。在 Flow 中选择 **连接组件** 并选中该文件夹。Flow 会核对四个文件的 SHA-256，并将它们复制至应用目录，不会修改原文件。运行安装程序前，请核对发布页面上的 SHA-256。暂停的文件下载恢复时将从头开始。

### Components / Компоненты / 组件

- [yt-dlp 2026.11.17.232707](https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/tag/2026.11.17.232707): `yt-dlp.exe` for Windows x64
- [FFmpeg 9.0.1 essentials](https://github.com/GyanD/codexffmpeg/releases/tag/9.0.1): `ffmpeg-9.0.1-essentials_build.7z`; use `ffmpeg.exe` and `ffprobe.exe` from its `bin` folder
- [Deno v2.9.8](https://github.com/denoland/deno/releases/tag/v2.9.8): `deno-x86_64-pc-windows-msvc.zip`; use `deno.exe`

| File | SHA-256 |
| --- | --- |
| `yt-dlp.exe` | `75159ec1013cffc33a5e18fb7d78ae0d008eff51b4a95db57f963859e4d7ffda` |
| `ffmpeg.exe` | `72a489eccd008c2ec2c0a5856c5c75bc3d8bbfa90166c4566865c246445e6aa3` |
| `ffprobe.exe` | `19202b23c0043f15ad1b7bce2344f406fd52bd6efd8f995ce02e7392a1cec52f` |
| `deno.exe` | `924397800533d3eb0ed0c889b20ad70e18b970d93acd8135bc043f425e528266` |

The installer does not bundle or host these third-party executables. Setup only downloads pinned versions after you click the install button. It does not update them in the background. Their publishers provide the licenses and source code.
