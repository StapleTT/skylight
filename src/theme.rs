//! The images of the cursor theme.
//!
//! `find` recognizes which one is on the screen. That is only needed because Hyprland (0.57 at least) tells that the cursor
//! changed, but delivers its image empty: https://github.com/hyprwm/Hyprland/discussions/15896.
//!
//! On a virtual screen, Hyprland always draws the cursor into the picture. `hide` gives it a theme of invisible images there,
//! each with a width of its own that tells which one it stands for.
use crate::cursor::Cursor;
use crate::display::{evaluate, hyprctl};
use anyhow::{Context, Result};
use std::env::{split_paths, var_os};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Mean difference of a color, from 0 to 255, up to which an image counts as recognized.
const TOLERANCE: u32 = 6;

const HIDDEN: &str = "skylight-hidden";
const HIDDEN_WIDTH: u32 = 33;
/// No real cursor of these widths has it.
const HIDDEN_HEIGHT: u32 = 7;
/// Kind of an image in an Xcursor file.
const IMAGE: u32 = 0xfffd0002;

/// The cursors of CSS and Wayland, each with older names that themes may have instead.
const SHAPES: &[&str] = &[
    "default left_ptr",
    "pointer hand2 pointing_hand",
    "text xterm ibeam",
    "wait watch",
    "progress left_ptr_watch",
    "vertical-text",
    "crosshair cross",
    "cell plus",
    "help question_arrow whats_this",
    "context-menu",
    "copy dnd-copy",
    "alias dnd-link",
    "move fleur dnd-move",
    "all-scroll",
    "no-drop dnd-none",
    "not-allowed crossed_circle forbidden",
    "grab openhand hand1",
    "grabbing closedhand",
    "e-resize right_side",
    "w-resize left_side",
    "n-resize top_side",
    "s-resize bottom_side",
    "ne-resize top_right_corner",
    "nw-resize top_left_corner",
    "se-resize bottom_right_corner",
    "sw-resize bottom_left_corner",
    "ew-resize sb_h_double_arrow",
    "ns-resize sb_v_double_arrow",
    "nesw-resize fd_double_arrow",
    "nwse-resize bd_double_arrow",
    "col-resize split_h",
    "row-resize split_v",
    "zoom-in",
    "zoom-out",
];

/// Which of the shapes an image of this size in the invisible theme stands for.
pub fn hidden_shape(size: (u32, u32)) -> Option<usize> {
    let shape = size.0.checked_sub(HIDDEN_WIDTH)? as usize;
    (size.1 == HIDDEN_HEIGHT && shape < SHAPES.len()).then_some(shape)
}

/// What names the theme, as far as it is set.
const VARIABLES: [&str; 4] = ["XCURSOR_THEME", "XCURSOR_SIZE", "XCURSOR_PATH", "HYPRCURSOR_THEME"];

static FROM_HYPRLAND: Mutex<Option<[String; 4]>> = Mutex::new(None);

/// Ask Hyprland which theme it uses. Its configuration may set the variables only for itself and for what it starts, and a
/// service is neither.
pub async fn learn() {
    let names = VARIABLES.map(|name| format!("os.getenv('{name}') or ''")).join(", ");
    // Only errors come back as text.
    let run = crate::helper(&["hyprctl", "eval", &format!(r"error('=' .. table.concat({{ {names} }}, '\n'), 0)")]).output();
    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(2), run).await else {
        return;
    };
    if let Some(values) = parse(&String::from_utf8_lossy(&output.stdout)) {
        *FROM_HYPRLAND.lock().unwrap() = Some(values);
    }
}

fn parse(answer: &str) -> Option<[String; 4]> {
    let values: Vec<String> = answer.trim_end_matches('\n').split_once('=')?.1.split('\n').map(Into::into).collect();
    // Hyprland leaves out nothing, but empty ones at the end went with the line's end.
    (values.len() <= VARIABLES.len()).then(|| std::array::from_fn(|i| values.get(i).cloned().unwrap_or_default()))
}

/// One of the variables, from skylight's own environment if Hyprland did not tell.
fn var(name: &str) -> Option<String> {
    let told = FROM_HYPRLAND.lock().unwrap().clone();
    let value = match told {
        Some(values) => VARIABLES.iter().position(|v| *v == name).map(|i| values[i].clone()),
        None => std::env::var(name).ok(),
    };
    value.filter(|v| !v.is_empty())
}

/// Make Hyprland's own cursors invisible. Returns the name and size of the theme to go back to.
pub async fn hide() -> Result<(String, String)> {
    learn().await;
    let folder = roots().into_iter().next().context("no folder for cursor themes")?.join(HIDDEN);
    std::fs::create_dir_all(folder.join("cursors"))?;
    std::fs::write(folder.join("index.theme"), format!("[Icon Theme]\nName={HIDDEN}\nHidden=true\n"))?;
    for (width, names) in (HIDDEN_WIDTH..).zip(SHAPES) {
        for name in names.split(' ') {
            std::fs::write(folder.join("cursors").join(name), invisible(width))?;
        }
    }
    // Hyprland would hand the theme on to GTK apps.
    evaluate("hl.config({ cursor = { sync_gsettings_theme = false } })").await?;
    hyprctl(&["setcursor", HIDDEN, "24"]).await?;
    let theme = var("HYPRCURSOR_THEME").or_else(|| var("XCURSOR_THEME")).unwrap_or("default".into());
    Ok((theme, nominal_size().to_string()))
}

/// An Xcursor file with one image.
fn invisible(width: u32) -> Vec<u8> {
    let words = [16, 0x10000, 1, IMAGE, 24, 28, 36, IMAGE, 24, 1, width, HIDDEN_HEIGHT, 0, 0, 0];
    let mut file = b"Xcur".to_vec();
    file.extend(words.iter().flat_map(|w: &u32| w.to_le_bytes()));
    file.resize(file.len() + (width * HIDDEN_HEIGHT * 4) as usize, 0);
    file
}

fn nominal_size() -> u32 {
    var("XCURSOR_SIZE").and_then(|s| s.parse().ok()).unwrap_or(24)
}

/// One of the shapes as the user's own theme has it, for a screen with this scale.
// ponytail: only the first image of an animated cursor
pub fn shape(shape: usize, scale: f64) -> Option<Cursor> {
    let size = (nominal_size() as f64 * scale) as i64;
    let folders = folders();
    let files = folders
        .iter()
        .flat_map(|f| SHAPES[shape].split(' ').map(move |name| f.join("cursors").join(name)));
    files.filter_map(|path| std::fs::read(path).ok()).find_map(|file| {
        let images = read(&file, |_, _| true);
        images
            .into_iter()
            .min_by_key(|(nominal, _)| (*nominal as i64 - size).abs())
            .map(|(_, cursor)| Cursor {
                name: css_name(SHAPES[shape]),
                ..cursor
            })
    })
}

fn css_name(names: &'static str) -> &'static str {
    names.split(' ').next().unwrap()
}

fn roots() -> Vec<PathBuf> {
    let home = PathBuf::from(var_os("HOME").unwrap_or_default());
    match var("XCURSOR_PATH") {
        Some(path) => split_paths(&path).collect(),
        None => vec![home.join(".local/share/icons"), home.join(".icons"), "/usr/share/icons".into()],
    }
}

/// Where the theme that the environment names may be, followed by those it is based on.
fn folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = vec![];
    let mut name = var("XCURSOR_THEME").unwrap_or("default".into());
    for _ in 0..5 {
        let these: Vec<_> = roots().iter().map(|r| r.join(&name)).collect();
        let next = these.iter().find_map(|f| parent(f));
        folders.extend(these);
        let Some(next) = next else { break };
        name = next;
    }
    folders
}

/// A part of the screen, as RGB.
pub struct Area {
    pub width: usize,
    pub pixels: Vec<[u8; 3]>,
}

#[derive(Debug, PartialEq)]
pub enum Found {
    Hidden,
    Image(Cursor),
    Unknown,
}

pub struct Theme(Vec<Cursor>);

impl Theme {
    /// All images of this width in the theme that the environment names.
    // ponytail: only Xcursor themes; one in Hyprland's own format is not recognized and the viewer sees an arrow
    pub fn load(width: u32) -> Self {
        let mut images = vec![];
        for folder in folders() {
            let folder = folder.join("cursors");
            let mut add = |file: PathBuf, name: &'static str| {
                for (_, image) in read(&std::fs::read(file).unwrap_or_default(), |w, _| w == width) {
                    let same = |i: &Cursor| (i.width, i.hotspot, &i.pixels) == (image.width, image.hotspot, &image.pixels);
                    if !images.iter().any(same) {
                        images.push(Cursor { name, ..image });
                    }
                }
            };
            // Those with a name first, as themes often have the same image under several.
            for names in SHAPES {
                names.split(' ').for_each(|name| add(folder.join(name), css_name(names)));
            }
            for file in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                add(file.path(), "");
            }
            if !images.is_empty() {
                break;
            }
        }
        Self(images)
    }

    /// The same area with and without the cursor in it.
    pub fn find(&self, with: &Area, without: &Area) -> Found {
        if with.width != without.width || with.pixels.len() != without.pixels.len() {
            return Found::Unknown;
        }
        let width = with.width;
        let differences: Vec<u32> = with.pixels.iter().zip(&without.pixels).map(|(a, b)| difference(*a, *b)).collect();
        let changed = || {
            differences
                .iter()
                .enumerate()
                .filter(|(_, d)| **d > 0)
                .map(|(i, _)| (i % width, i / width))
        };
        let Some(left) = changed().map(|p| p.0).min() else {
            return Found::Hidden;
        };
        let top = changed().next().unwrap().1;
        let everything: u32 = differences.iter().sum();

        let mut best = (u32::MAX, None);
        for cursor in &self.0 {
            // The first rows and columns may be too faint to make a difference.
            for (dx, dy) in (0..9).map(|i| (i % 3, i / 3)) {
                let (Some(left), Some(top)) = (left.checked_sub(dx), top.checked_sub(dy)) else {
                    continue;
                };
                let (w, h) = (cursor.width as usize, cursor.height as usize);
                if left + w > width || (top + h) * width > with.pixels.len() {
                    continue;
                }
                // What the cursor does not explain: within it, and all around it.
                let (mut error, mut covered) = (0, 0);
                let mut visible = 0;
                for (i, &[r, g, b, a]) in cursor.pixels.as_chunks::<4>().0.iter().enumerate() {
                    let at = (top + i / w) * width + left + i % w;
                    let under = without.pixels[at];
                    let mix = |c: u8, under: u8| ((c as u32 * a as u32 + under as u32 * (255 - a as u32) + 127) / 255) as u8;
                    error += difference([mix(r, under[0]), mix(g, under[1]), mix(b, under[2])], with.pixels[at]);
                    covered += differences[at];
                    visible += (a > 0) as u32;
                }
                let error = (error + everything - covered) / (3 * visible.max(1));
                if error < best.0 {
                    best = (error, Some(cursor));
                }
            }
        }
        match best {
            (error, Some(cursor)) if error <= TOLERANCE => Found::Image(cursor.clone()),
            _ => Found::Unknown,
        }
    }
}

fn difference(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(b) as u32).sum()
}

fn parent(folder: &Path) -> Option<String> {
    let index = std::fs::read_to_string(folder.join("index.theme")).ok()?;
    let names = index.lines().find_map(|l| l.strip_prefix("Inherits")?.trim_start().strip_prefix('='))?;
    Some(names.split([',', ';']).next()?.trim().to_owned())
}

/// The images in an Xcursor file whose width and height are accepted, with their nominal sizes. It has a header, a table of
/// contents, and chunks with an image each.
fn read(file: &[u8], accept: impl Fn(u32, u32) -> bool) -> Vec<(u32, Cursor)> {
    let number = |at: usize| Some(u32::from_le_bytes(*file.get(at..)?.first_chunk()?));
    let image = |entry: usize| {
        if number(entry)? != IMAGE {
            return None;
        }
        let at = number(entry + 8)? as usize;
        let (w, h) = (number(at + 16)?, number(at + 20)?);
        let hotspot = (number(at + 24)? as i32, number(at + 28)? as i32);
        if w == 0 || w > 1024 || h > 1024 || !accept(w, h) {
            return None;
        }
        let cursor = Cursor::new(file.get(at + 36..)?.get(..(w * h * 4) as usize)?, w as usize, hotspot);
        Some((number(entry + 4)?, cursor))
    };
    if !file.starts_with(b"Xcur") {
        return vec![];
    }
    let (start, count) = (number(4).unwrap_or(0) as usize, number(12).unwrap_or(0) as usize);
    (0..count.min(1000))
        .filter_map(|i| image(start + 12 * i))
        .filter(|(_, c)| c.width > 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An arrow of 3x3, a bar of 1x5 and a dash of 5x1, all white with a faint edge.
    fn theme() -> Theme {
        let shape = |width: u16, height: u16, inside: &dyn Fn(u16, u16) -> bool| Cursor {
            width,
            height,
            hotspot: (0, 0),
            pixels: (0..width * height)
                .flat_map(|i| [255, 255, 255, if inside(i % width, i / width) { 255 } else { 20 }])
                .collect(),
            name: "",
        };
        Theme(vec![shape(3, 3, &|x, y| x <= y), shape(1, 5, &|_, _| true), shape(5, 1, &|_, _| true)])
    }

    fn draw(cursor: &Cursor, (x, y): (usize, usize), under: &Area) -> Area {
        let mut pixels = under.pixels.clone();
        for (i, p) in cursor.pixels.as_chunks::<4>().0.iter().enumerate() {
            let at = (y + i / cursor.width as usize) * under.width + x + i % cursor.width as usize;
            for c in 0..3 {
                pixels[at][c] = ((p[c] as u32 * p[3] as u32 + pixels[at][c] as u32 * (255 - p[3] as u32)) / 255) as u8;
            }
        }
        Area { width: under.width, pixels }
    }

    #[test]
    fn reads_what_hyprland_uses() {
        let read = |answer| parse(answer).map(|values| values.join("|"));
        assert_eq!(read("error: =Tahoe\n24\n/a=b:/c\nHypr\n").as_deref(), Some("Tahoe|24|/a=b:/c|Hypr"));
        assert_eq!(read("error: =Tahoe\n24\n\n\n").as_deref(), Some("Tahoe|24||"));
        assert_eq!(read("error: =\n\n\n\n").as_deref(), Some("|||"));
        assert_eq!(read("unknown request\n"), None);
    }

    #[test]
    fn recognizes_what_is_drawn() {
        let theme = theme();
        let under = Area {
            width: 16,
            pixels: (0..256).map(|i| [i as u8 / 2, 100, 200 - i as u8 / 2]).collect(),
        };
        for cursor in &theme.0 {
            for at in [(0, 0), (6, 7), (11, 11)] {
                assert_eq!(theme.find(&draw(cursor, at, &under), &under), Found::Image(cursor.clone()));
            }
        }
        assert_eq!(theme.find(&under, &under), Found::Hidden);
        let other = Cursor {
            width: 4,
            height: 4,
            hotspot: (0, 0),
            pixels: vec![255; 64],
            name: "",
        };
        assert_eq!(theme.find(&draw(&other, (5, 5), &under), &under), Found::Unknown);
        assert_eq!(theme.find(&under, &Area { width: 16, pixels: vec![] }), Found::Unknown);
    }

    #[test]
    fn reads_a_cursor_file() {
        let words = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let mut file = b"Xcur".to_vec();
        file.extend(words(&[16, 0x10000, 1, 0xfffd0002, 24, 28]));
        file.extend(words(&[36, 0xfffd0002, 24, 1, 2, 1, 1, 0, 0, 0xffff0000, 0]));
        let cursors = read(&file, |w, h| (w, h) == (2, 1));
        assert_eq!(cursors.len(), 1);
        assert_eq!(cursors[0].0, 24);
        let cursors = [cursors[0].1.clone()];
        assert_eq!(
            (cursors[0].width, cursors[0].height, &cursors[0].pixels[..]),
            (1, 1, &[255, 0, 0, 255][..])
        );
        assert!(read(&file, |w, _| w == 3).is_empty());
        for length in 0..file.len() {
            read(&file[..length], |_, _| true); // must not panic
        }
    }

    #[test]
    fn tells_invisible_cursors_apart() {
        let widths = std::cell::RefCell::new(vec![]);
        for (width, _) in (HIDDEN_WIDTH..).zip(SHAPES) {
            let seen = |w, h| {
                widths.borrow_mut().push((w, h));
                true
            };
            assert!(read(&invisible(width), seen).is_empty(), "there is nothing to see");
        }
        let shapes: Vec<_> = widths.take().into_iter().map(hidden_shape).collect();
        assert_eq!(shapes, (0..SHAPES.len()).map(Some).collect::<Vec<_>>());
        assert_eq!(hidden_shape((32, 7)), None);
        assert_eq!(hidden_shape((33, 33)), None);
        assert_eq!(hidden_shape((33 + SHAPES.len() as u32, 7)), None);
    }
}
