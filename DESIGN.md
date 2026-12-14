# BlinkDesk Design System (`DESIGN.md`)

> Powered by **[TuDouPn/LiquidGlass-Vue](https://github.com/TuDouPn/LiquidGlass-Vue)** (**冰晶高透 · Frosted Crystal** preset) — translucent refractive glass surfaces floating over a soft luminous ambient mesh (`#95C9FF · #F2ACE2 · #FFE29D` on `#EDF0F5`), paired with capsule (`999px`) Frosted Crystal buttons and `20px–26px` specular-rimmed Bento glass cards.

---

## 1. Visual Architecture

- **Ambient Refractive Backdrop**: Soft `#EDF0F5` mist canvas illuminated by subtle diffused radial color glows (`#95C9FF` sky blue, `#F2ACE2` petal rose, `#FFE29D` warm sun). Zero opaque harsh edges.
- **Floating Glass Containers (`GlassCard`)**:
  - Windows `pc-agent` replaces the flush edge-to-edge sidebar and flat topbar with a **floating glass sidebar card** (`22px` radius) and a **floating capsule status bar** (`rounded-full`) hovering above the ambient backdrop.
  - Translucent `~62%` white glass (`#FFFFFF` alpha-blended over the backdrop) with a crisp `1px` specular white inner highlight rim and soft diffused drop shadow.
- **冰晶高透 Buttons (`Frosted Crystal GlassButton`)**:
  - **All buttons use full-pill (`radius = height / 2`) capsule geometry**, zero hard top plastic glare strips.
  - **Primary Crystal Button**: Translucent sky-sapphire crystal (`#3291FF` at `30–42%` over bright frost + `#3291FF @ 52%` crystal border + `#0F3A7A` high-contrast deep sapphire ink).
  - **Secondary Clear Crystal Button**: Translucent frosted white (`#FFFFFF` at `42–60%` over underlying layer + bright `1px` specular white rim + `#14171F` ink).
  - **Danger Crystal Button**: Soft rose crystal (`#EF4444 @ 18%` + `#EF4444 @ 40%` rim + `#B91C1C` ink).

---

## 2. Color & Optical Tokens

| Role | Hex / Alpha | GDI `COLORREF` (`0x00BBGGRR`) | Usage |
| :--- | :--- | :--- | :--- |
| **Backdrop Base (`bg`)** | `#EDF0F5` | `0x00F5F0ED` | Base luminous canvas (`card.vue` `#edf0f5`) |
| **Titlebar / Top Mist** | `#EEF2F8` | `0x00F8F2EE` | Matches DWM caption seamlessly to top ambient edge |
| **Ambient Glow Blue** | `#95C9FF` | `0x00FFC995` | Top-left optical refraction glow |
| **Ambient Glow Pink** | `#F2ACE2` | `0x00E2ACF2` | Top-right optical refraction glow |
| **Ambient Glow Gold** | `#FFE29D` | `0x009DE2FF` | Bottom-center warm ambient glow |
| **Glass Surface (`surface`)** | `#FFFFFF` (`62%`) | `0x00FFFFFF` | Translucent Bento `GlassCard` fill |
| **Glass Subtile (`surface_2`)** | `#F6F8FC` | `0x00FCF8F6` | Nested glass pill / solid `EDIT` control well |
| **Crystal Tint (`prompt_bg`)** | `#EDF5FF` | `0x00FFF5ED` | Subtle sky-crystal accent tile |
| **Specular Rim (`border`)** | `#DCE5F2` | `0x00F2E5DC` | Outer crystal hairline (`1px` subtle cool edge) |
| **Strong Border (`border_dash`)** | `#C3D3E8` | `0x00E8D3C3` | Input & crystal button border |
| **Ink Primary (`text_1`)** | `#14171F` | `0x001F1714` | Primary carbon ink (zero pure black) |
| **Ink Secondary (`text_2`)** | `#4B5568` | `0x0068554B` | Body labels, descriptions |
| **Ink Muted (`text_3`)** | `#7A8599` | `0x0099857A` | Eyebrows, hints |
| **Crystal Primary (`accent`)** | `#3291FF` | `0x00FF9132` | `LiquidGlass-Vue` focus & crystal blue accent |
| **Crystal Deep Ink (`hero_ink`)** | `#0F3A7A` | `0x007A3A0F` | Primary Frosted Crystal button label |
| **Crystal Soft (`accent_soft`)** | `#DCEEFF` | `0x00FFEEDC` | Translucent blue crystal fill |
| **Crystal Border (`accent_border`)** | `#8EC2FF` | `0x00FFC28E` | Translucent blue crystal rim |
| **Emerald (`green`)** | `#0E8A4A` | `0x004A8A0E` | `● LIVE` badge |
| **Emerald Soft (`green_soft`)** | `#DCF5E7` | `0x00E7F5DC` | Live capsule fill |
| **Emerald Border (`green_border`)** | `#A7E3C2` | `0x00C2E3A7` | Live capsule edge |
| **Amber (`warn`)** | `#D97706` | `0x000677D9` | Warning state |
| **Danger (`danger`)** | `#B91C1C` | `0x001C1CB9` | Destructive crystal label |
| **Danger Soft (`danger_soft`)** | `#FEE2E2` | `0x00E2E2FE` | Destructive crystal fill |
| **Danger Border (`danger_border`)** | `#FCA5A5` | `0x00A5A5FC` | Destructive crystal border |
