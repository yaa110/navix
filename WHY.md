# Why Navix?

The terminal emulator is the program I spend the most time in every day, so I wanted to know how one actually works instead of treating it as a black box. I started writing Navix from scratch to learn about PTYs, VT parsers, binary space partitioning, and (something completely new to me) GPU programming, rendering pipelines, and shaders.

It didn't start as a serious project. As I got further in, though, I realized it could become one. Handling lots of PTY instances, single-pass rendering, and reusing already-rendered glyphs and rows all meant making real decisions on hot paths. I wrote down the details of those choices in [`docs`](docs/) directory.

## Why not just use an existing terminal?

I know there are plenty of battle-tested terminals out there: [Alacritty](https://github.com/alacritty/alacritty), [Ghostty](https://github.com/ghostty-org/ghostty), [WezTerm](https://github.com/wezterm/wezterm), [Kitty](https://github.com/kovidgoyal/kitty), [iTerm2](https://github.com/gnachman/iterm2), [foot](https://github.com/yonasBSD/foot), [Terminator](https://github.com/gnome-terminator/terminator), and [others](https://github.com/topics/terminal-emulator). I've used and read through many of them for years, and honestly they inspired me to finish my own.

- **Alacritty** pioneered GPU-accelerated terminals, but it doesn't include a modern chrome for tabs and panes, which I need every day. Running `tmux` or `zellij` inside it isn't a real fix for me; they were built for different things, not to fill in missing UI on a terminal. Text-based multiplexers make copying text annoying and add an extra *parse and re-encode* hop on PTY output, which adds noticeable overhead and latency (That I learned about after writing Navix).
- **Ghostty** is powerful and feature-rich, and it was my main terminal for two years. Rarely, I hit OOM crashes that closed the whole app, which pushed me to try writing a terminal myself in Rust.
- **Kitty** pushed things forward with new escape sequences (like high-quality images in the terminal), though combining a Python layer for orchestration and UI logic with a C core adds CPython boundary complexity and extra memory/startup overhead compared to a single-language native binary.

To be clear, my goal was never to build the fastest terminal in the world. Pointing out those trade-offs isn't meant to knock other people's work. They're just the things that pushed me to build my own tool, learn from it, and have fun along the way.

## Current status

[Navix](https://github.com/yaa110/navix) isn't a "Yet Another" terminal emulator, just like none of the other terminals are. It's not a toy either; it's my daily driver. It has bugs, sure, but it's stable enough for real work every day.

It also has the [features](https://github.com/yaa110/navix#features) I kept missing elsewhere:

- Pinned tabs.
- Restoring scrollback history on startup.
- Built-in support for Arabic and Persian text.
- Floating and stacked panes (something I liked in [Zellij](https://github.com/zellij-org/zellij) and missed in native terminals).
- A feature-rich quick terminal mode for running commands when I'm outside the main window (By pressing F12).

## On AI assistance

Once the core worked and the hot paths were sorted out, I ran into a time problem. Building a solo-developed terminal with every last detail takes more chores than I have free time after work. So this isn't 100% hand-typed. A lot of the chores were written with AI models, while I handled the design, decisions, and supervision. For example, I spent a lot of time tuning the chrome pixel by pixel until I liked how it felt.

## Wrapping up

Building something this complex from scratch has been a good ride. I didn't use external crates for the PTY layer, VTE parser, or most other terminal internals. The one real exception is [`cosmic-text`](https://github.com/pop-os/cosmic-text) and [`swash`](https://github.com/dfrg/swash) for text shaping, which would have taken way more time and knowledge than I had.

It started as a learning project, and it ended up as an everyday tool in my toolbox.
