# Third-party notices — HK Live Wallpaper

HK Live Wallpaper is MIT-licensed (see LICENSE). Portions of the
Windows host architecture were adapted from the following project,
used under its MIT license:

## M7Wall

- Project: M7Wall / M7Wallpaper — https://github.com/aamir-dev7/M7Wall
- Copyright (c) 2026 Minato Dev7
- License: MIT

Adapted in: `crates/hk-host-windows/src/shell.rs` (desktop slot
discovery/attach architecture), `crates/hk-core/src/governor.rs`
(governor concept, reimplemented), and (v4, 2026-12-27)
`crates/hk-daemon/src/app.rs` — egui studio style patterns adapted
from M7Wall `crates/studio/src/style.rs` / `views.rs` (dark palette
approach, Segoe UI loading, gallery cards in a ScrollArea, clipped
card text, glow-mesh background), reimplemented with HK branding.
M7Wall code was read for reference only, never run. Original MIT permission notice:

> Permission is hereby granted, free of charge, to any person
> obtaining a copy of this software and associated documentation
> files (the "Software"), to deal in the Software without
> restriction, including without limitation the rights to use,
> copy, modify, merge, publish, distribute, sublicense, and/or
> sell copies of the Software, and to permit persons to whom the
> Software is furnished to do so, subject to the following
> conditions:
>
> The above copyright notice and this permission notice shall be
> included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
> EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
> OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
> NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
> HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
> WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
> FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
> OTHER DEALINGS IN THE SOFTWARE.

Future adopted dependencies (windows-rs, wgpu, interprocess, …)
get their own entries here when they land in Cargo.toml.
