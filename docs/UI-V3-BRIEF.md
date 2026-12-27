# HK Live Wallpaper v3 — UI brief (Art Director 9-line)
Concept: sunset control deck for a living desktop. Direction: dark ink, orange->purple->teal signature.
Type: Segoe UI (native, crisp at small sizes). Color: ink #121416, panel #1c1f24, card #23282e, HK orange #e87a1f, purple #7a5ac8, teal #2ec9b8.
Layout: header + logo mark, folder bar, thumbnail card grid, control row, status line.
Signature: gradient rule + layered borders (Kubai-inspired) + drawn vector icon family (play/next/stop/folder/refresh/logs/power), no emoji glyphs.
Motion: none decorative; LIVE badge + selected border show state. Voice: plain, friendly.
Refuse: pills, stock Win32 grey, emoji icons. Buttons rectangular curved 12px (house rule).
Refs: OpenDesign index searched (no css hits for dark media gallery); Awwwards search no match; Kubai layered/two-tone icon language adapted as GDI vectors, no code copied.

## v4 note (2026-12-27) — egui studio gallery replaces GDI GUI
v3 GDI owner-draw broke on hk-pc (white bg, blank thumbs, missing
labels). Root cause: per-paint GDI brush leaks (header gradient =
1 brush/pixel column/paint, never deleted) exhausting the ~10k GDI
object quota, plus synchronous shell thumbnails starving paint.
v4: egui/eframe (glow) dark gallery in the M7Wall studio spirit
(MIT, credited), HK ink/panel/card + orange #e87a1f/purple/teal,
Segoe UI, cards with shell thumbnails (worker thread, gradient+
filename fallback, never white), rectangular curved 12px buttons
with drawn icons + always-visible labels, LIVE badge, selected
card orange+purple border. Engine/tray on own thread so playback
ticks while GUI hidden to tray. Hesham's screen is the proof.
