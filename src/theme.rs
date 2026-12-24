//! Finds out which image of the cursor theme is on the screen.
//!
//! Only needed because Hyprland (0.57 at least) tells that the cursor changed, but delivers its image empty:
//! https://github.com/hyprwm/Hyprland/discussions/15896. Delete this together with its use in cursor.rs when that is fixed.
use crate::cursor::Cursor;
use std::env::{split_paths, var, var_os};
use std::path::{Path, PathBuf};

/// Mean difference of a color, from 0 to 255, up to which an image counts as recognized.
const TOLERANCE: u32 = 6;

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
        let home = PathBuf::from(var_os("HOME").unwrap_or_default());
        let roots = match var_os("XCURSOR_PATH") {
            Some(path) => split_paths(&path).collect(),
            None => vec![home.join(".local/share/icons"), home.join(".icons"), "/usr/share/icons".into()],
        };
        let mut images = vec![];
        let mut name = var("XCURSOR_THEME").unwrap_or("default".into());
        for _ in 0..5 {
            let mut inherits = None;
            for folder in roots.iter().map(|r| r.join(&name)) {
                for file in std::fs::read_dir(folder.join("cursors")).into_iter().flatten().flatten() {
                    let file = std::fs::read(file.path()).unwrap_or_default();
                    for image in read(&file, width) {
                        if !images.contains(&image) {
                            images.push(image);
                        }
                    }
                }
                inherits = inherits.or_else(|| parent(&folder));
            }
            match inherits {
                Some(parent) if images.is_empty() => name = parent,
                _ => break,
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

/// The images of a width in an Xcursor file: a header, a table of contents, and chunks with an image each.
fn read(file: &[u8], width: u32) -> Vec<Cursor> {
    let number = |at: usize| Some(u32::from_le_bytes(*file.get(at..)?.first_chunk()?));
    let image = |entry: usize| {
        const IMAGE: u32 = 0xfffd0002;
        if number(entry)? != IMAGE {
            return None;
        }
        let at = number(entry + 8)? as usize;
        let (w, h) = (number(at + 16)?, number(at + 20)?);
        let hotspot = (number(at + 24)? as i32, number(at + 28)? as i32);
        if w != width || h > 1024 {
            return None;
        }
        Some(Cursor::new(file.get(at + 36..)?.get(..(w * h * 4) as usize)?, w as usize, hotspot))
    };
    if !file.starts_with(b"Xcur") || width == 0 || width > 1024 {
        return vec![];
    }
    let (start, count) = (number(4).unwrap_or(0) as usize, number(12).unwrap_or(0) as usize);
    (0..count.min(1000))
        .filter_map(|i| image(start + 12 * i))
        .filter(|c| c.width > 0)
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
        let cursors = read(&file, 2);
        assert_eq!(cursors.len(), 1);
        assert_eq!(
            (cursors[0].width, cursors[0].height, &cursors[0].pixels[..]),
            (1, 1, &[255, 0, 0, 255][..])
        );
        assert!(read(&file, 3).is_empty());
        for length in 0..file.len() {
            read(&file[..length], 2); // must not panic
        }
    }
}
