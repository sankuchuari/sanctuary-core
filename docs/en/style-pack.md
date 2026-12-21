# `.style` Web Style Component Pack Specification

**English** | [简体中文](../zh/style-pack.md) · [Back to README](../../README.en.md) · [Usage Guide](./usage.md) · [OBS Streaming Guide](./obs-streaming.md)

Sanctuary Core packages all frontend stylesheets, scripts, and static background images into portable **`.style` component packs** stored under `styles/`. The default built-in pack is **`styles/Material-Design-3.style/`**.

Developers who fork the project or create custom themes can duplicate or add a `<pack-name>.style` directory and switch `style_pack` in `setting.json` without touching any Rust source code.

---

## 1. Directory Layout

Each `.style` pack is a self-contained directory named `<pack-name>.style`:

```text
styles/
└── Material-Design-3.style/
    ├── manifest.json           # Pack metadata, asset order, background & effect toggles
    ├── backgrounds/            # Static web background images (light & dark variants)
    │   ├── README.md           # Quick guide for placing background images
    │   ├── light.webp          # (Example) Light-mode background image
    │   └── dark.webp           # (Example) Dark-mode background image
    ├── styles/                 # Modular CSS files (concatenated in manifest order)
    │   ├── base.css            # Theme tokens, base typography & layout framework
    │   ├── background.css      # Static background (#sanctuaryBgImage) & Canvas layer
    │   ├── cards.css           # Content cards & post skins
    │   └── cursor.css          # Custom cursor styles
    └── scripts/                # Frontend scripts (concatenated in manifest order)
        ├── core.js             # Core UI interactions, theme toggle, media & rendering
        ├── background.js       # Canvas geometric background animation
        └── cursor.js           # Custom cursor interaction script
```

> **Runtime Loading & Fallback**: Sanctuary Core reads `styles/<style_pack>.style/` directly from disk at runtime (refresh the browser to see edits immediately). If disk files are missing, it transparently falls back to the compile-time embedded `Material-Design-3.style` bundle.

---

## 2. `manifest.json` Schema

```json
{
  "name": "Material-Design-3",
  "display_name": "Material Design 3",
  "version": "1.0.0",
  "author": "Sanctuary Project",
  "description": "Default Material Design 3 web style pack with static background support and toggleable Canvas effects.",
  "styles": [
    "styles/base.css",
    "styles/background.css",
    "styles/cards.css",
    "styles/cursor.css"
  ],
  "scripts": [
    "scripts/core.js",
    "scripts/background.js",
    "scripts/cursor.js"
  ],
  "background": {
    "image_light": "",
    "image_dark": "",
    "size": "cover",
    "position": "center center",
    "opacity": 1.0,
    "blur_px": 0,
    "overlay_scrim_light": "rgba(255, 255, 255, 0.25)",
    "overlay_scrim_dark": "rgba(12, 13, 18, 0.45)",
    "enable_canvas_effect": true
  },
  "effects": {
    "enable_custom_cursor": true
  }
}
```

### Field Reference

- **`name` / `display_name` / `version` / `author` / `description`**: Pack identity and metadata.
- **`styles`**: Ordered list of relative CSS paths loaded and bundled by the server.
- **`scripts`**: Ordered list of relative JS paths loaded and bundled by the server.
- **`background`**: Controls static background images, readability scrims, and Canvas effect visibility.
- **`effects.enable_custom_cursor`**: Enables or disables the custom cursor effect (`true` / `false`).

---

## 3. Background Images & Canvas Effect Layering

The HTML shell (`src/web/page/shell.rs`) renders two stacked background layers:

```html
<!-- Bottom layer: static background image + readability scrim -->
<div id="sanctuaryBgImage" aria-hidden="true"></div>
<!-- Top layer: optional animated Canvas effect -->
<canvas id="bgTrianglesCanvas" aria-hidden="true"></canvas>
```

### 3.1 Adding Background Images

1. Drop your image(s) into `styles/<your-pack>.style/backgrounds/` (e.g., `wallpaper.webp`).
2. Supported extensions: `.jpg`, `.jpeg`, `.png`, `.webp`, `.avif`, `.gif`, `.svg`.
3. Assets are served safely at `/style-assets/backgrounds/<filename>` (path traversal via `..` is blocked).
4. Set `image_light` and/or `image_dark` in `manifest.json` to the filename (or `backgrounds/<filename>`).

### 3.2 Three Common Background Modes

| Mode | `image_light` / `image_dark` | `enable_canvas_effect` | Result |
| :--- | :--- | :--- | :--- |
| **Canvas Only (Default)** | `""` | `true` | Theme base color with animated Canvas geometry |
| **Static Image Only (No Animation)** | Image filename(s) | **`false`** | Hides the Canvas layer and displays only your static wallpaper + scrim |
| **Static Image + Canvas Overlay** | Image filename(s) | **`true`** | Renders your static wallpaper underneath with translucent Canvas effects layered on top |

### 3.3 Visual Tuning Options

- **`image_light` / `image_dark`**: Separate images for light and dark themes. If only `image_light` is set, dark mode reuses it with `overlay_scrim_dark`.
- **`size` / `position`**: Maps to CSS `background-size` (`cover`, `contain`) and `background-position` (`center center`, `center top`).
- **`opacity`**: Background image opacity (`0.0`–`1.0`).
- **`blur_px`**: Gaussian blur radius in pixels (e.g., `4.0` for a soft frosted wallpaper look).
- **`overlay_scrim_light` / `overlay_scrim_dark`**: Readability scrim color painted over the wallpaper; set to `"transparent"` to disable.

---

## 4. Creating & Activating a Custom `.style` Pack

1. **Duplicate the default pack**:
   ```bash
   cp -r styles/Material-Design-3.style styles/My-Custom-Theme.style
   ```
2. **Update `manifest.json`**: Change `name` to `"My-Custom-Theme"` and customize `display_name`, `author`, `background`, and `effects`.
3. **Customize design tokens & assets**:
   - Colors, typography & layout: edit `styles/base.css`.
   - Cards, backgrounds & cursor: edit `styles/cards.css`, `styles/background.css`, and `styles/cursor.css`.
   - Static wallpaper: drop images into `backgrounds/` and reference them in `manifest.json`.
4. **Activate the pack**:
   - Set `"style_pack": "My-Custom-Theme"` in `setting.json` (or via **Settings → Configuration** in the GUI; omit the `.style` suffix).
   - Save and refresh your browser.

---

## 5. Best Practices

- **Keep paths relative**: Only relative paths inside the `.style` pack are allowed; absolute paths or `..` segments are rejected for security.
- **Preserve core DOM IDs**: Keep `#sanctuaryBgImage` and `#bgTrianglesCanvas` intact when customizing `background.css` or `background.js`.
- **Optimize wallpaper size**: Prefer `.webp` or `.avif` images between `300 KB` and `1.5 MB` for fast first paint.
