// HK Live Wallpaper — cover geometry (pure, unit-testable with gjs).
//
// Made with ❤️ by HotShells WSP — https://www.hotshells.net
//
// One standard fit (Hesham 2026-12-20): always cover the screen,
// centre-crop overflow, no black bars, no fit options.
// coverRect(srcW, srcH, dstW, dstH) -> {width, height, x, y}

export function coverRect(srcW, srcH, dstW, dstH) {
    if (!(srcW > 0) || !(srcH > 0) || !(dstW > 0) || !(dstH > 0))
        return {width: dstW, height: dstH, x: 0, y: 0};
    const scale = Math.max(dstW / srcW, dstH / srcH);
    const width = Math.ceil(srcW * scale);
    const height = Math.ceil(srcH * scale);
    return {
        width,
        height,
        x: Math.round((dstW - width) / 2),
        y: Math.round((dstH - height) / 2),
    };
}

export function isStillImagePath(path) {
    return /\.(png|jpe?g|webp|bmp)$/i.test(path ?? '');
}
