# backgrounds/

将日/夜间静态背景图（`.webp` / `.avif` / `.jpg` / `.png` / `.gif` / `.svg`）放入此目录，并在 `manifest.json` 的 `background.image_light` / `image_dark` 中填写相对路径（例如 `"backgrounds/day.webp"`）。

> 安全说明：请使用普通文件与普通目录，勿使用符号链接（symlink）或以 `.` 开头的隐藏路径段，运行时无竞争句柄加载器会直接拒绝此类路径。
