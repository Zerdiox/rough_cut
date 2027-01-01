use crate::mpv::Commands;
use libmpv2_sys::{
    mpv_command_ret, mpv_format, mpv_format_MPV_FORMAT_BYTE_ARRAY, mpv_format_MPV_FORMAT_INT64,
    mpv_format_MPV_FORMAT_NODE_MAP, mpv_format_MPV_FORMAT_NONE, mpv_format_MPV_FORMAT_STRING,
    mpv_free_node_contents, mpv_node, mpv_node__bindgen_ty_1,
};
use std::ffi::{CStr, c_char};
use std::iter;
use std::ptr;
use std::slice;

const THE_PICTURE_WITHOUT_SUBTITLES_AS_RGBA: [&CStr; 3] = [c"screenshot-raw", c"video", c"rgba"];
const WIDTH: &str = "w";
const HEIGHT: &str = "h";
const FROM_ONE_ROW_TO_THE_NEXT: &str = "stride";
const FORMAT: &str = "format";
const PIXELS: &str = "data";
const RGBA: &str = "rgba";
const BYTES_IN_A_PIXEL: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screenshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("libmpv gave no picture of what it shows: libmpv error {code}")]
    Refused { code: i32 },
    #[error("libmpv answered with a value of format {format} where a map was expected")]
    NotAMap { format: mpv_format },
    #[error("libmpv's answer tells no {0}, or not as the kind of value it should be")]
    NotTold(&'static str),
    #[error("libmpv gave the picture as {0:?}, not as {RGBA}")]
    NotRgba(String),
    #[error(
        "a picture of {width} by {height} pixels whose rows lie {stride} bytes apart cannot be \
         read from {bytes} bytes"
    )]
    Unreadable {
        width: i64,
        height: i64,
        stride: i64,
        bytes: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AsLibmpvGaveIt<'a> {
    width: i64,
    height: i64,
    stride: i64,
    format: String,
    pixels: &'a [u8],
}

struct AnswerFreedWhenDropped(mpv_node);

impl Drop for AnswerFreedWhenDropped {
    fn drop(&mut self) {
        unsafe { mpv_free_node_contents(&raw mut self.0) };
    }
}

pub fn of_the_picture_shown_now(player: &Commands) -> Result<Screenshot, Error> {
    let mut command: Vec<*const c_char> = THE_PICTURE_WITHOUT_SUBTITLES_AS_RGBA
        .iter()
        .map(|word| word.as_ptr())
        .chain(iter::once(ptr::null()))
        .collect();
    let mut answer = mpv_node {
        u: mpv_node__bindgen_ty_1 { int64: 0 },
        format: mpv_format_MPV_FORMAT_NONE,
    };
    let code = unsafe { mpv_command_ret(player.handle(), command.as_mut_ptr(), &raw mut answer) };
    if code < 0 {
        return Err(Error::Refused { code });
    }
    let answer = AnswerFreedWhenDropped(answer);
    packed(&as_libmpv_gave_it(&answer.0)?)
}

fn as_libmpv_gave_it(answer: &mpv_node) -> Result<AsLibmpvGaveIt<'_>, Error> {
    let mut width = None;
    let mut height = None;
    let mut stride = None;
    let mut format = None;
    let mut pixels = None;
    for (name, value) in named_values_in(answer)? {
        match name.to_str() {
            Ok(WIDTH) => width = whole_number_in(value),
            Ok(HEIGHT) => height = whole_number_in(value),
            Ok(FROM_ONE_ROW_TO_THE_NEXT) => stride = whole_number_in(value),
            Ok(FORMAT) => format = text_in(value),
            Ok(PIXELS) => pixels = bytes_in(value),
            _ => {}
        }
    }
    Ok(AsLibmpvGaveIt {
        width: width.ok_or(Error::NotTold(WIDTH))?,
        height: height.ok_or(Error::NotTold(HEIGHT))?,
        stride: stride.ok_or(Error::NotTold(FROM_ONE_ROW_TO_THE_NEXT))?,
        format: format
            .ok_or(Error::NotTold(FORMAT))?
            .to_string_lossy()
            .into_owned(),
        pixels: pixels.ok_or(Error::NotTold(PIXELS))?,
    })
}

fn named_values_in(map: &mpv_node) -> Result<Vec<(&CStr, &mpv_node)>, Error> {
    if map.format != mpv_format_MPV_FORMAT_NODE_MAP {
        return Err(Error::NotAMap { format: map.format });
    }
    let list = unsafe { map.u.list };
    let Some(list) = (unsafe { list.as_ref() }) else {
        return Ok(Vec::new());
    };
    let count = usize::try_from(list.num).unwrap_or(0);
    if count == 0 || list.keys.is_null() || list.values.is_null() {
        return Ok(Vec::new());
    }
    let names = unsafe { slice::from_raw_parts(list.keys, count) };
    let values = unsafe { slice::from_raw_parts(list.values, count) };
    Ok(names
        .iter()
        .zip(values)
        .filter(|(name, _value)| !name.is_null())
        .map(|(name, value)| (unsafe { CStr::from_ptr(*name) }, value))
        .collect())
}

fn whole_number_in(value: &mpv_node) -> Option<i64> {
    if value.format != mpv_format_MPV_FORMAT_INT64 {
        return None;
    }
    Some(unsafe { value.u.int64 })
}

fn text_in(value: &mpv_node) -> Option<&CStr> {
    if value.format != mpv_format_MPV_FORMAT_STRING {
        return None;
    }
    let text = unsafe { value.u.string };
    if text.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(text) })
}

fn bytes_in(value: &mpv_node) -> Option<&[u8]> {
    if value.format != mpv_format_MPV_FORMAT_BYTE_ARRAY {
        return None;
    }
    let array = unsafe { value.u.ba };
    let array = unsafe { array.as_ref() }?;
    if array.data.is_null() {
        return None;
    }
    Some(unsafe { slice::from_raw_parts(array.data.cast::<u8>(), array.size) })
}

fn packed(given: &AsLibmpvGaveIt<'_>) -> Result<Screenshot, Error> {
    if given.format != RGBA {
        return Err(Error::NotRgba(given.format.clone()));
    }
    let unreadable = || Error::Unreadable {
        width: given.width,
        height: given.height,
        stride: given.stride,
        bytes: given.pixels.len(),
    };
    let at_least_one = |given: i64| u32::try_from(given).ok().filter(|count| *count > 0);
    let width = at_least_one(given.width).ok_or_else(unreadable)?;
    let height = at_least_one(given.height).ok_or_else(unreadable)?;
    let rows = usize::try_from(height).map_err(|_| unreadable())?;
    let bytes_in_a_row = usize::try_from(width)
        .ok()
        .and_then(|pixels| pixels.checked_mul(BYTES_IN_A_PIXEL))
        .ok_or_else(unreadable)?;
    let from_one_row_to_the_next = usize::try_from(given.stride)
        .ok()
        .filter(|stride| *stride >= bytes_in_a_row)
        .ok_or_else(unreadable)?;
    let rgba: Vec<u8> = given
        .pixels
        .chunks(from_one_row_to_the_next)
        .take(rows)
        .map(|row_and_what_follows| row_and_what_follows.get(..bytes_in_a_row))
        .collect::<Option<Vec<&[u8]>>>()
        .filter(|rows_read| rows_read.len() == rows)
        .ok_or_else(unreadable)?
        .concat();
    Ok(Screenshot {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::{AsLibmpvGaveIt, Error, Screenshot, packed};

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const PADDING: [u8; 4] = [7, 7, 7, 7];

    fn two_by_two_as<'a>(format: &str, stride: i64, pixels: &'a [u8]) -> AsLibmpvGaveIt<'a> {
        AsLibmpvGaveIt {
            width: 2,
            height: 2,
            stride,
            format: format.to_owned(),
            pixels,
        }
    }

    #[test]
    fn rows_that_lie_side_by_side_are_the_picture_as_it_is() {
        let pixels = [RED, GREEN, BLUE, WHITE].concat();

        assert_eq!(
            packed(&two_by_two_as("rgba", 8, &pixels)),
            Ok(Screenshot {
                width: 2,
                height: 2,
                rgba: pixels.clone(),
            })
        );
    }

    #[test]
    fn what_lies_between_the_end_of_a_row_and_the_next_row_is_left_out() {
        let pixels = [RED, GREEN, PADDING, BLUE, WHITE, PADDING].concat();

        assert_eq!(
            packed(&two_by_two_as("rgba", 12, &pixels)),
            Ok(Screenshot {
                width: 2,
                height: 2,
                rgba: [RED, GREEN, BLUE, WHITE].concat(),
            })
        );
    }

    #[test]
    fn the_last_row_need_not_be_followed_by_what_lies_between_rows() {
        let pixels = [RED, GREEN, PADDING, BLUE, WHITE].concat();

        assert_eq!(
            packed(&two_by_two_as("rgba", 12, &pixels)).map(|screenshot| screenshot.rgba),
            Ok([RED, GREEN, BLUE, WHITE].concat())
        );
    }

    #[test]
    fn a_picture_in_another_order_of_colours_is_refused_by_its_format() {
        let pixels = [RED, GREEN, BLUE, WHITE].concat();

        assert_eq!(
            packed(&two_by_two_as("bgr0", 8, &pixels)),
            Err(Error::NotRgba("bgr0".to_owned()))
        );
    }

    #[test]
    fn fewer_bytes_than_the_rows_need_are_refused() {
        let pixels = [RED, GREEN, BLUE].concat();

        assert_eq!(
            packed(&two_by_two_as("rgba", 8, &pixels)),
            Err(Error::Unreadable {
                width: 2,
                height: 2,
                stride: 8,
                bytes: 12,
            })
        );
    }

    #[test]
    fn rows_nearer_to_each_other_than_a_row_is_long_or_counted_backwards_are_refused() {
        let pixels = [RED, GREEN, BLUE, WHITE].concat();

        for stride in [7, 0, -8] {
            assert_eq!(
                packed(&two_by_two_as("rgba", stride, &pixels)),
                Err(Error::Unreadable {
                    width: 2,
                    height: 2,
                    stride,
                    bytes: 16,
                })
            );
        }
    }

    #[test]
    fn a_picture_without_pixels_is_refused() {
        for (width, height) in [(0, 2), (2, 0), (-2, 2), (2, -2), (i64::MAX, 2)] {
            let given = AsLibmpvGaveIt {
                width,
                height,
                stride: 8,
                format: "rgba".to_owned(),
                pixels: &[],
            };

            assert_eq!(
                packed(&given),
                Err(Error::Unreadable {
                    width,
                    height,
                    stride: 8,
                    bytes: 0,
                })
            );
        }
    }

    #[test]
    fn what_went_wrong_is_told_in_one_line() {
        assert_eq!(
            Error::Refused { code: -12 }.to_string(),
            "libmpv gave no picture of what it shows: libmpv error -12"
        );
        assert_eq!(
            Error::NotTold("stride").to_string(),
            "libmpv's answer tells no stride, or not as the kind of value it should be"
        );
        assert_eq!(
            Error::NotRgba("bgr0".to_owned()).to_string(),
            "libmpv gave the picture as \"bgr0\", not as rgba"
        );
        assert_eq!(
            Error::Unreadable {
                width: 1920,
                height: 1080,
                stride: -7680,
                bytes: 8_294_400,
            }
            .to_string(),
            "a picture of 1920 by 1080 pixels whose rows lie -7680 bytes apart cannot be read \
             from 8294400 bytes"
        );
    }
}
