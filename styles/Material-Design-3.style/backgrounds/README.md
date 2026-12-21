# 网页背景图摆放目录（`backgrounds/`）

将你的网页背景图片（支持 `.jpg`、`.jpeg`、`.png`、`.webp`、`.avif`、`.gif`）直接放入此目录，然后在同级样式包的 `manifest.json` 中填写相对路径即可生效。

## 示例配置

```json
"background": {
  "image_light": "backgrounds/day.webp",
  "image_dark": "backgrounds/night.webp",
  "size": "cover",
  "position": "center center",
  "opacity": 1.0,
  "blur_px": 0,
  "overlay_scrim_light": "rgba(255, 255, 255, 0.28)",
  "overlay_scrim_dark": "rgba(12, 13, 18, 0.48)",
  "enable_canvas_effect": false
}
```

- **仅使用静态背景图（关闭网页动效）**：配置 `image_light` / `image_dark`，并将 `enable_canvas_effect` 设为 `false`。
- **背景图与动态几何画布叠加使用**：配置 `image_light` / `image_dark`，并将 `enable_canvas_effect` 保持为 `true`。
- **仅使用纯色与动态几何画布（默认）**：将 `image_light` 与 `image_dark` 留空 `""`，`enable_canvas_effect` 设为 `true`。
