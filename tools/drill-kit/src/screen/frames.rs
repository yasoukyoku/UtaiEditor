// SPDX-License-Identifier: GPL-3.0-or-later
//! What a captured picture of a window shows. Nothing here looks at a screen.

/// This much of an edge of the client area is not judged, because the frame of the window and its round corners reach in.
const MARGIN: i32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub fn size(self) -> Size {
        Size {
            width: self.right - self.left,
            height: self.bottom - self.top,
        }
    }
}

/// How far the client area of a window lies inside its visible bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets(Rect);
impl Insets {
    /// Both in the same pixels of the screen.
    pub fn between(bounds: Rect, client: Rect) -> Self {
        Self(Rect {
            left: client.left - bounds.left,
            top: client.top - bounds.top,
            right: bounds.right - client.right,
            bottom: bounds.bottom - client.bottom,
        })
    }
    /// The part of a captured surface that is judged. The window fills only `content` of it, and the rest holds anything.
    /// `None` if nothing is left.
    pub fn judged(self, content: Size, surface: Size) -> Option<Rect> {
        let area = Rect {
            left: (self.0.left + MARGIN).max(0),
            top: (self.0.top + MARGIN).max(0),
            right: (content.width - self.0.right - MARGIN).min(surface.width),
            bottom: (content.height - self.0.bottom - MARGIN).min(surface.height),
        };
        (area.left < area.right && area.top < area.bottom).then_some(area)
    }
}

/// The judged part of a picture, row after row from the top. A pixel is 0xAARRGGBB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub size: Size,
    pub pixels: Vec<u32>,
}

/// The alpha of a pixel says nothing about what a person sees.
const COLOUR: u32 = 0x00FF_FFFF;

/// What a picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Black,
    /// One other colour.
    Blank,
    Good,
}
impl Look {
    pub fn of(frame: &Frame) -> Self {
        let all = frame.pixels.len();
        let mostly = |colour: u32| {
            let same = frame.pixels.iter().filter(|it| **it & COLOUR == colour);
            same.count() * 100 >= all * 99
        };
        // The compositor gives black where nothing was drawn, so this comes first.
        if mostly(0) {
            return Self::Black;
        }
        // A colour with more than half of the pixels is the one that is left when each other pixel takes one of it away.
        let (mut colour, mut left) = (0, 0_usize);
        for pixel in &frame.pixels {
            let pixel = pixel & COLOUR;
            if left == 0 {
                colour = pixel;
            }
            if pixel == colour {
                left += 1;
            } else {
                left -= 1;
            }
        }
        if mostly(colour) {
            Self::Blank
        } else {
            Self::Good
        }
    }
}

/// What one look at the window counts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    Black,
    /// No new picture since the last look, although the page draws all the time.
    Stale,
    Blank,
    Good,
}

/// `new` is the newest picture since the last look, and `shown` is what the window showed until then. A window that is black
/// counts as black also if it gives no new picture: that is what a dead compositor looks like.
pub fn sample(new: Option<Look>, shown: &mut Option<Look>) -> Sample {
    *shown = new.or(*shown);
    match (*shown, new) {
        (Some(Look::Black), _) => Sample::Black,
        (_, None) => Sample::Stale,
        (_, Some(Look::Blank)) => Sample::Blank,
        _ => Sample::Good,
    }
}

/// The picture as a file of Windows, which every viewer reads.
pub fn bitmap(frame: &Frame) -> Vec<u8> {
    const HEADERS: u32 = 14 + 40;
    let bytes = frame.pixels.len() as u32 * 4;
    let mut file = b"BM".to_vec();
    for number in [HEADERS + bytes, 0, HEADERS, 40] {
        file.extend(number.to_le_bytes());
    }
    // A negative height says that the top row comes first.
    for number in [frame.size.width, -frame.size.height] {
        file.extend(number.to_le_bytes());
    }
    // One plane of 32 bits for each pixel, not compressed.
    file.extend([1, 0, 32, 0]);
    file.extend([0; 24]);
    file.extend(frame.pixels.iter().flat_map(|pixel| pixel.to_le_bytes()));
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 100 x 10 pixels: `count` of them have the first colour, the others the second one.
    fn frame(count: usize, colour: u32, other: u32) -> Frame {
        let size = Size {
            width: 100,
            height: 10,
        };
        let pixels = (0..1000)
            .map(|place| if place < count { colour } else { other })
            .collect();
        Frame { size, pixels }
    }

    #[test]
    fn a_picture_is_black_or_blank_from_99_of_100_pixels_on() {
        for (count, colour, other, look) in [
            (1000, 0xFF00_0000, 0, Look::Black),
            (990, 0xFF00_0000, 0xFFFF_FFFF, Look::Black),
            (989, 0xFF00_0000, 0xFFFF_FFFF, Look::Good),
            // Without alpha it is as black.
            (1000, 0, 0, Look::Black),
            (500, 0, 0xFF00_0000, Look::Black),
            (1000, 0xFFFF_FFFF, 0, Look::Blank),
            (990, 0xFFFF_FFFF, 0, Look::Blank),
            (989, 0xFFFF_FFFF, 0, Look::Good),
            (500, 0x00FF_FFFF, 0xFFFF_FFFF, Look::Blank),
            (500, 0xFF11_2233, 0xFF33_2211, Look::Good),
            // One step beside black in one part is not black.
            (1000, 0xFF00_0001, 0, Look::Blank),
            (1000, 0xFF01_0000, 0, Look::Blank),
        ] {
            let given = Look::of(&frame(count, colour, other));
            assert_eq!(given, look, "{count} of {colour:08X}, the rest {other:08X}");
        }
    }

    /// The majority is found wherever it lies.
    #[test]
    fn the_place_of_the_pixels_does_not_matter() {
        let mut picture = frame(5, 0xFF11_2233, 0xFFFF_FFFF);
        assert_eq!(Look::of(&picture), Look::Blank);
        picture.pixels.reverse();
        assert_eq!(Look::of(&picture), Look::Blank);
        for place in (0..1000).step_by(200) {
            picture.pixels[place] = 0;
        }
        assert_eq!(Look::of(&picture), Look::Blank);
    }

    #[test]
    fn no_colour_of_the_theme_is_black() {
        let tokens = include_str!("../../../../ui/src/generated/tokens.css");
        let colours: Vec<u32> = tokens
            .lines()
            .filter_map(|line| line.trim().strip_prefix("--c-")?.split_once(": #"))
            .map(|(_, value)| u32::from_str_radix(value.trim_end_matches(';'), 16).unwrap())
            .collect();
        // The ground of the darkest panes.
        assert!(colours.contains(&0x11_1212));
        for colour in colours {
            assert_eq!(Look::of(&frame(1000, colour, 0)), Look::Blank);
        }
    }

    #[test]
    fn black_comes_before_a_missing_picture_and_that_before_the_rest() {
        let (black, blank, good) = (Some(Look::Black), Some(Look::Blank), Some(Look::Good));
        for (new, before, expected) in [
            (black, good, Sample::Black),
            // The window turned black, and no new picture came after it.
            (None, black, Sample::Black),
            (good, black, Sample::Good),
            (None, good, Sample::Stale),
            (None, blank, Sample::Stale),
            (None, None, Sample::Stale),
            (blank, good, Sample::Blank),
            (good, None, Sample::Good),
        ] {
            let mut shown = before;
            assert_eq!(sample(new, &mut shown), expected, "{new:?} {before:?}");
            assert_eq!(shown, new.or(before));
        }
    }

    #[test]
    fn only_the_client_area_of_the_window_is_judged() {
        let bounds = Rect {
            left: 100,
            top: 50,
            right: 900,
            bottom: 650,
        };
        let client = Rect {
            left: 101,
            top: 82,
            right: 899,
            bottom: 649,
        };
        let insets = Insets::between(bounds, client);
        let area = Rect {
            left: 9,
            top: 40,
            right: 791,
            bottom: 591,
        };
        let size = |width, height| Size { width, height };
        let content = bounds.size();
        assert_eq!(content, size(800, 600));
        assert_eq!(insets.judged(content, content), Some(area));
        // After a window shrank, the surface is still larger, and after it grew, it is still smaller.
        assert_eq!(insets.judged(content, size(1600, 1200)), Some(area));
        let cut = Rect {
            right: 400,
            bottom: 300,
            ..area
        };
        assert_eq!(insets.judged(content, size(400, 300)), Some(cut));
        for nothing in [size(0, 0), size(17, 600), size(800, 48)] {
            assert_eq!(insets.judged(nothing, content), None, "{nothing:?}");
        }
    }

    #[test]
    fn a_bitmap_begins_with_the_top_row() {
        let size = Size {
            width: 2,
            height: 3,
        };
        let pixels = (1..=6).collect();
        let file = bitmap(&Frame { size, pixels });
        let number = |at: usize| i32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!(&file[..2], b"BM");
        assert_eq!(file.len(), 54 + 6 * 4);
        assert_eq!([2, 10, 14].map(number), [file.len() as i32, 54, 40]);
        assert_eq!([18, 22].map(number), [2, -3]);
        assert_eq!(file[26..30], [1, 0, 32, 0]);
        assert_eq!([54, 58, 74].map(number), [1, 2, 6]);
    }
}
