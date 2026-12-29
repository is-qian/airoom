#[cfg(target_os = "linux")]
use std::path::PathBuf;
use tauri::image::Image;
use tauri::{AppHandle, Manager};

const WINDOW_BASE_PNG: &[u8] = include_bytes!("../icons/128x128@2x.png");
const TRAY_BASE_PNG: &[u8] = include_bytes!("../icons/128x128.png");

const GLYPHS_3X5: &[(char, [u8; 5])] = &[
    ('0', [0b111, 0b101, 0b101, 0b101, 0b111]),
    ('1', [0b010, 0b110, 0b010, 0b010, 0b111]),
    ('2', [0b111, 0b001, 0b111, 0b100, 0b111]),
    ('3', [0b111, 0b001, 0b111, 0b001, 0b111]),
    ('4', [0b101, 0b101, 0b111, 0b001, 0b001]),
    ('5', [0b111, 0b100, 0b111, 0b001, 0b111]),
    ('6', [0b111, 0b100, 0b111, 0b101, 0b111]),
    ('7', [0b111, 0b001, 0b001, 0b010, 0b010]),
    ('8', [0b111, 0b101, 0b111, 0b101, 0b111]),
    ('9', [0b111, 0b101, 0b111, 0b001, 0b111]),
    ('+', [0b000, 0b010, 0b111, 0b010, 0b000]),
];

fn glyph_rows(ch: char) -> Option<[u8; 5]> {
    GLYPHS_3X5.iter().find(|(c, _)| *c == ch).map(|(_, g)| *g)
}

fn blend_pixel(rgba: &mut [u8], width: u32, height: u32, x: i32, y: i32, src: [u8; 4]) {
    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 || src[3] == 0 {
        return;
    }
    let idx = ((y as u32 * width + x as u32) * 4) as usize;
    let sa = src[3] as f32 / 255.0;
    let da = rgba[idx + 3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return;
    }
    for c in 0..3 {
        let sc = src[c] as f32 / 255.0;
        let dc = rgba[idx + c] as f32 / 255.0;
        let out_c = (sc * sa + dc * da * (1.0 - sa)) / out_a;
        rgba[idx + c] = (out_c * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    rgba[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Renders a bright red unread count pill onto the top-right corner of an RGBA icon.
pub fn render_badged_icon(
    base_png: &[u8],
    count: u32,
    large_tray_badge: bool,
) -> Option<Image<'static>> {
    let base = Image::from_bytes(base_png).ok()?;
    let width = base.width();
    let height = base.height();
    let mut rgba = base.rgba().to_vec();

    if count == 0 {
        return Some(Image::new_owned(rgba, width, height));
    }

    let label = if count > 99 {
        "99+".to_string()
    } else {
        count.to_string()
    };
    let chars: Vec<char> = label.chars().collect();
    let w_f = width as f32;
    let h_f = height as f32;

    // Make the tray badge slightly larger so it stays crisp when scaled down to 22-32px.
    let radius = if large_tray_badge {
        (w_f * 0.27).max(10.0)
    } else {
        (w_f * 0.21).max(10.0)
    };
    let border = (radius * 0.14).max(2.0);
    let digit_scale = ((radius * 0.17) as i32).max(2);

    let text_cols = chars.len() as i32 * 3 + (chars.len().saturating_sub(1)) as i32;
    let text_w = (text_cols * digit_scale) as f32;
    let text_h = (5 * digit_scale) as f32;

    let half_inner_span = ((text_w * 0.5 + radius * 0.28) - radius).max(0.0);
    let margin = (w_f * 0.03).max(2.0);
    let cy = margin + radius + border;
    let cx_right = w_f - margin - radius - border;
    let cx_left = (cx_right - half_inner_span * 2.0).max(margin + radius + border);
    let center_x = (cx_left + cx_right) * 0.5;

    let outer_r = radius + border;
    let y_min = ((cy - outer_r - 2.0).floor() as i32).max(0);
    let y_max = ((cy + outer_r + 2.0).ceil() as i32).min(height as i32 - 1);
    let x_min = ((cx_left - outer_r - 2.0).floor() as i32).max(0);
    let x_max = ((cx_right + outer_r + 2.0).ceil() as i32).min(width as i32 - 1);

    for py in y_min..=y_max {
        for px in x_min..=x_max {
            let x = px as f32 + 0.5;
            let y = py as f32 + 0.5;
            let clamped_x = x.clamp(cx_left, cx_right);
            let dist = ((x - clamped_x).powi(2) + (y - cy).powi(2)).sqrt();

            if dist <= radius - 0.5 {
                blend_pixel(&mut rgba, width, height, px, py, [239, 68, 68, 255]);
            } else if dist <= radius + 0.5 {
                let t = (dist - (radius - 0.5)).clamp(0.0, 1.0);
                let r = (239.0 * (1.0 - t) + 255.0 * t).round() as u8;
                let g = (68.0 * (1.0 - t) + 255.0 * t).round() as u8;
                let b = (68.0 * (1.0 - t) + 255.0 * t).round() as u8;
                blend_pixel(&mut rgba, width, height, px, py, [r, g, b, 255]);
            } else if dist <= outer_r - 0.5 {
                blend_pixel(&mut rgba, width, height, px, py, [255, 255, 255, 255]);
            } else if dist <= outer_r + 0.8 {
                let alpha = ((1.0 - (dist - (outer_r - 0.5)) / 1.3) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                blend_pixel(&mut rgba, width, height, px, py, [255, 255, 255, alpha]);
            }
        }
    }

    let start_x = (center_x - text_w * 0.5).round() as i32;
    let start_y = (cy - text_h * 0.5).round() as i32;
    for (ci, ch) in chars.iter().enumerate() {
        let Some(rows) = glyph_rows(*ch) else {
            continue;
        };
        let gx_base = start_x + (ci as i32 * 4) * digit_scale;
        for (ry, row_bits) in rows.iter().enumerate() {
            for rx in 0..3 {
                if (row_bits >> (2 - rx)) & 1 == 1 {
                    for sy in 0..digit_scale {
                        for sx in 0..digit_scale {
                            let px = gx_base + rx * digit_scale + sx;
                            let py = start_y + ry as i32 * digit_scale + sy;
                            if py >= 0 && py < h_f as i32 {
                                blend_pixel(
                                    &mut rgba,
                                    width,
                                    height,
                                    px,
                                    py,
                                    [255, 255, 255, 255],
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    Some(Image::new_owned(rgba, width, height))
}

pub fn render_window_icon(count: u32) -> Option<Image<'static>> {
    render_badged_icon(WINDOW_BASE_PNG, count, false)
}

pub fn render_tray_icon(count: u32) -> Option<Image<'static>> {
    render_badged_icon(TRAY_BASE_PNG, count, true)
}

pub fn apply_unread_badge(app: &AppHandle, count: u32) {
    if let Some(win) = app.get_webview_window("main") {
        if let Some(icon) = render_window_icon(count) {
            let _ = win.set_icon(icon);
        }
        let _ = win.set_badge_count(if count > 0 { Some(count as i64) } else { None });
    }

    #[cfg(target_os = "linux")]
    emit_linux_dock_badge(count);

    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Some(icon) = render_tray_icon(count) {
            let _ = tray.set_icon(Some(icon));
        }
        let label = if count > 0 {
            if count > 99 {
                "99+".to_string()
            } else {
                count.to_string()
            }
        } else {
            String::new()
        };
        let _ = tray.set_title(Some(label));
        let tip = if count > 0 {
            format!("({count}) airoom")
        } else {
            "airoom".to_string()
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

#[cfg(target_os = "linux")]
fn emit_linux_dock_badge(count: u32) {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    use zbus::zvariant::{ObjectPath, Value};

    static DBUS_CONN: OnceLock<Option<zbus::blocking::Connection>> = OnceLock::new();
    let Some(conn) = DBUS_CONN
        .get_or_init(|| zbus::blocking::Connection::session().ok())
        .as_ref()
    else {
        return;
    };

    let Ok(path) = ObjectPath::try_from("/dev/airoom/desktop/LauncherEntry") else {
        return;
    };
    let mut props: HashMap<&str, Value<'_>> = HashMap::new();
    props.insert("count", Value::from(count as i64));
    props.insert("count-visible", Value::from(count > 0));

    for app_uri in [
        "application://dev.airoom.desktop.desktop",
        "application://airoom.desktop",
    ] {
        let _ = conn.emit_signal(
            None::<&str>,
            &path,
            "com.canonical.Unity.LauncherEntry",
            "Update",
            &(app_uri, &props),
        );
    }
}

pub fn spawn_system_notification(title: String, body: String) {
    let clean_title: String = title
        .replace(['\r', '\n'], " ")
        .trim()
        .chars()
        .take(100)
        .collect();
    let clean_body_raw: String = body
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let clean_body: String = if clean_body_raw.is_empty() {
        "New message".to_string()
    } else {
        clean_body_raw.chars().take(240).collect()
    };
    if clean_title.is_empty() {
        return;
    }

    std::thread::spawn(move || {
        #[cfg(target_os = "linux")]
        {
            let mut cmd = std::process::Command::new("notify-send");
            cmd.arg("--app-name=airoom")
                .arg("--urgency=normal")
                .arg("--hint=string:desktop-entry:dev.airoom.desktop");
            if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                let icon_path = home.join(".local/share/icons/hicolor/256x256/apps/dev.airoom.desktop.png");
                if icon_path.is_file() {
                    cmd.arg("--icon").arg(icon_path);
                }
            }
            cmd.arg("--").arg(&clean_title).arg(&clean_body);
            let _ = cmd.status();
        }

        #[cfg(target_os = "macos")]
        {
            let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!(
                "display notification \"{}\" with title \"{}\"",
                esc(&clean_body),
                esc(&clean_title)
            );
            let _ = std::process::Command::new("osascript")
                .arg("-e")
                .arg(script)
                .status();
        }

        #[cfg(target_os = "windows")]
        {
            let _ = (&clean_title, &clean_body);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badged_icon_renders_clean_and_red_badge() {
        let clean = render_window_icon(0).expect("clean icon");
        assert_eq!(clean.width(), 256);
        assert_eq!(clean.height(), 256);

        let one = render_window_icon(1).expect("badge 1");
        assert_eq!(one.width(), 256);
        assert_ne!(clean.rgba(), one.rgba());

        let many = render_tray_icon(128).expect("badge 99+");
        assert_eq!(many.width(), 128);
        // Ensure bright red badge pixels exist in the top-right quadrant
        let rgba = many.rgba();
        let mut found_red = false;
        for y in 0..64 {
            for x in 64..128 {
                let idx = (y * 128 + x) * 4;
                if rgba[idx] == 239 && rgba[idx + 1] == 68 && rgba[idx + 2] == 68 {
                    found_red = true;
                    break;
                }
            }
            if found_red {
                break;
            }
        }
        assert!(found_red, "expected red badge pixels in top-right quadrant");
    }
}
