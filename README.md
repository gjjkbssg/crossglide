# CrossGlide

One keyboard and mouse for a Mac and a Windows PC. Push the cursor through the
edge of the Mac's screen and keep working on Windows.

CrossGlide is young and deliberately narrow: the Mac owns the keyboard and
mouse, one Windows PC receives them.

## What it does differently

- **Input is sent as state, not as a stream of deltas.** The cursor travels as
  an absolute position; key presses and clicks are numbered, acknowledged and
  resent over encrypted UDP. A lost packet does not drop a key, leave one stuck
  or stall the cursor, and a click lands where it was made.
- **Mac shortcuts work on Windows.** Cmd+C/V/Z, Cmd+Tab, Cmd+Space,
  Option+arrows and friends are translated to their Windows equivalents.
- **Copied text follows you** in both directions.
- **Nothing stays held.** If the link drops, Windows releases every key and the
  Mac takes its cursor back.

## Limits

- Mac controls Windows only, one pair of machines, no GUI.
- The clipboard shares text, not images or files.
- UAC prompts and the Windows sign-in screen cannot be controlled.
- The cursor is absolute, so games that need relative mouse motion are a poor
  fit, and anti-cheat software may reject simulated input.

## Use

Build on each machine with a recent Rust toolchain:

```
cargo build --release -p crossglide
```

On the Mac:

```
crossglide pair      # creates the shared key and prints the Windows command
crossglide install   # start at login
```

macOS asks once to allow `crossglide` under Privacy & Security > Accessibility.
After allowing it, run `crossglide install` again so the running copy picks the
permission up.

On Windows, from the folder holding both `crossglide.exe` and `crossglidew.exe`:

```
crossglide.exe agent --key <key from the Mac>   # first run saves the key; Ctrl+C to stop
crossglide.exe install                          # start at login, without a window
```

Windows finds the Mac on the local network by itself. The cursor crosses at the
Mac's right edge by default; to change it, add this to
`~/.config/crossglide/config.toml` and run `crossglide install` again:

```
[host]
side = "left"   # left, right, top or bottom
```

Ctrl+Cmd+Esc always brings the cursor back to the Mac. `crossglide doctor`
checks permissions, configuration and network on either machine.

## Develop

`cargo ci` runs formatting, lints for macOS and Windows, every test and the
repository policy checks.

## License

MIT or Apache-2.0, at your option.

---

# CrossGlide（中文）

用一套键盘鼠标同时控制 Mac 和 Windows。把光标推过 Mac 屏幕边缘，就到了 Windows 上。

项目还很新，范围也刻意收窄：键鼠接在 Mac 上，控制一台 Windows。

## 特点

- **传的是状态，不是增量。** 光标发绝对位置；按键和点击带序号、确认、重发，走加密
  UDP。丢包不会丢键、卡键或让光标停顿，点击落在你点的位置。
- **Mac 快捷键在 Windows 上照常用。** Cmd+C/V/Z、Cmd+Tab、Cmd+Space、Option+方向键
  等会翻译成 Windows 的对应操作。
- **剪贴板文字双向同步。**
- **不会卡键。** 连接断开时，Windows 松开所有按键，Mac 收回光标。

## 限制

- 只支持 Mac 控制 Windows，一对一，没有图形界面。
- 剪贴板只同步文字，不支持图片和文件。
- 控制不了 UAC 弹窗和 Windows 登录界面。
- 光标是绝对定位，需要相对鼠标移动的游戏不适合；反作弊软件可能拒绝模拟输入。

## 使用

两台机器各自用较新的 Rust 工具链编译：`cargo build --release -p crossglide`。

Mac 上依次运行 `crossglide pair`（生成密钥并打印 Windows 上要运行的命令）和
`crossglide install`（登录自启）。系统会要求在"隐私与安全性 > 辅助功能"里允许
`crossglide`，允许之后再运行一次 `crossglide install` 让它生效。

Windows 上，在同时放有 `crossglide.exe` 和 `crossglidew.exe` 的目录里，先运行
`crossglide.exe agent --key <Mac 上的密钥>` 保存密钥（Ctrl+C 停止），再运行
`crossglide.exe install`（登录自启，无窗口）。

默认从 Mac 屏幕右边缘穿越，可在 `~/.config/crossglide/config.toml` 的 `[host]` 里用
`side = "left"` 修改。Ctrl+Cmd+Esc 随时把光标拉回 Mac。
