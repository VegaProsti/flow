<h1 align="center"><img src="./docs/flow-readme-banner.svg" alt="Flow" width="900"></h1>

<p align="center">
  Загрузка видео и аудио для Windows<br>
  Video and audio downloader for Windows · Windows 视频和音频下载器
</p>

<p align="center">
  <strong><a href="https://github.com/VegaProsti/flow/releases/latest">↓ Скачать · Download · 下载</a></strong>
  &nbsp;·&nbsp; <a href="./docs/windows-components.md">Установка · Setup · 安装</a>
  &nbsp;·&nbsp; <a href="https://github.com/VegaProsti/flow/discussions">Отзывы · Feedback · 反馈</a>
</p>

<p align="center">
  Windows 11 x64 &nbsp;·&nbsp; <a href="#русский">Русский</a> &nbsp;·&nbsp; <a href="#english">English</a> &nbsp;·&nbsp; <a href="#简体中文">简体中文</a>
</p>

## Русский

Вставьте ссылку, выберите видео или аудио, настройте качество и добавьте загрузку в очередь.

1. На [странице последнего релиза](https://github.com/VegaProsti/flow/releases/latest) откройте **Assets** и скачайте установщик Windows x64, а не архив исходников.
2. Установите и откройте Flow. В версии **2.1.1** при первом запуске нажмите **Скачать и установить компоненты**: приложение загрузит и проверит около 101 МБ файлов от разработчиков. Без сети компоненты можно [подключить вручную](./docs/windows-components.md#русский).
3. Если Flow не запускается, проверьте наличие [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).

**Важно:** установщик 2.1.1 не подписан и не содержит сторонних компонентов. Сверьте SHA-256 по странице релиза. Скачивайте только то, на что у вас есть разрешение.

## English

Paste a link, choose video or audio, set the quality, and add the download to the queue.

1. Open **Assets** on the [latest release page](https://github.com/VegaProsti/flow/releases/latest) and download the Windows x64 installer, not the source archive.
2. Install and open Flow. In **2.1.1**, click **Download and install components** on first launch. Flow downloads about 101 MB from the publishers and verifies the files. If you are offline, you can [import the components manually](./docs/windows-components.md#english).
3. If Flow does not start, check whether [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) is installed.

**Note:** the 2.1.1 installer is unsigned and does not bundle third-party components. Verify its SHA-256 on the release page. Only download media you have permission to save.

## 简体中文

粘贴链接，选择视频或音频和所需的质量，然后将任务加入下载队列。

1. 打开[最新发布页面](https://github.com/VegaProsti/flow/releases/latest)的 **Assets**，下载 Windows x64 安装程序，而不是源代码压缩包。
2. 安装并打开 Flow。首次启动 **2.1.1** 时，点击 **下载并安装组件**。Flow 将从原发布方下载约 101 MB 的文件并进行验证。离线时也可以[手动连接组件](./docs/windows-components.md#简体中文)。
3. 如果无法启动 Flow，请检查是否已安装 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。

**注意：** 2.1.1 安装程序未签名，不附带第三方组件。请核对发布页面上的 SHA-256，并仅下载您有权保存的内容。

## Отзывы и ошибки · Feedback · 反馈

**[Идеи и вопросы · Ideas & questions · 建议与交流](https://github.com/VegaProsti/flow/discussions)** · **[Сообщить об ошибке · Report a bug · 报告问题](https://github.com/VegaProsti/flow/issues)**

- Для ошибки укажите версию Flow, версию Windows, шаги и текст ошибки. Не прикладывайте cookies, токены или приватные ссылки.
- For bugs, include the Flow version, Windows version, steps, and the error message. Do not include cookies, tokens, or private URLs.
- 报告问题时，请提供 Flow 和 Windows 版本、复现步骤及错误信息。请勿附上 Cookie、令牌或私密链接。

<details>
<summary>Сборка из исходников · Build from source · 从源代码构建</summary>

Use Node.js, the Rust MSVC x64 toolchain, and Visual Studio C++ Build Tools, then:

    npm ci
    mkdir .build
    pwsh -File scripts/package-windows-external.ps1 -ThirdPartyNotices ./Third-Party-Notices.txt -OutputDirectory ./releases/windows -TargetDirectory ./.build

The output is an unsigned Windows x64 installer and its SHA-256 checksum. Install the Microsoft Edge WebView2 Runtime separately if Windows does not already have it.

</details>

[Уведомления о сторонних компонентах · Third-party notices · 第三方组件声明](./Third-Party-Notices.txt)
