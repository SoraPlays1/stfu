//! The picture behind the settings. STFU keeps its own copy, so the original can be moved or deleted.
//!
//! Windows does the reading, so anything it can show will work.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::ColorImage;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatHeif, GUID_ContainerFormatPng,
    GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA, GUID_WICPixelFormat32bppPRGBA,
    IWICBitmapFrameDecode, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeFant, WICBitmapTransformFlipHorizontal,
    WICBitmapTransformFlipVertical, WICBitmapTransformOptions, WICBitmapTransformRotate0,
    WICBitmapTransformRotate90, WICBitmapTransformRotate180, WICBitmapTransformRotate270,
    WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{HSTRING, Result as Windows, w};

/// The usual kinds, to pick from more easily. Others may work too.
pub const EXTENSIONS: [&str; 12] = [
    "jpg", "jpeg", "jfif", "png", "webp", "gif", "bmp", "heic", "heif", "avif", "tif", "tiff",
];
pub const UNREADABLE: &str = "STFU can't read that picture. Try a JPG or PNG.";

/// The settings window's shape, sharp enough for a monitor scaled to 300%.
const LARGEST: (u32, u32) = (1320, 1980);

/// Where the picture is kept for this settings file.
pub fn file(settings_file: &Path) -> PathBuf {
    settings_file.with_file_name("background.png")
}

/// The picture chosen earlier, if there is one.
pub fn load(file: &Path) -> Option<ColorImage> {
    file.exists().then(|| read(file).ok()).flatten()
}

/// Copies a picture in, replacing the one before.
pub fn set(file: &Path, source: &Path) -> Result<ColorImage, String> {
    let picture = read(source).map_err(|_| UNREADABLE)?;
    // Swapping in a finished file means a crash can't leave half of one.
    let unfinished = file.with_extension("tmp");
    let folder = file.parent().unwrap_or(Path::new(""));
    fs::create_dir_all(folder)
        .and_then(|()| Ok(write(&unfinished, &picture)?))
        .and_then(|()| fs::rename(&unfinished, file))
        .map_err(|e| {
            let _ = fs::remove_file(&unfinished);
            format!("The picture couldn't be saved. {e}")
        })?;
    Ok(picture)
}

/// Deletes STFU's copy of the picture.
pub fn remove(file: &Path) -> Result<(), String> {
    fs::remove_file(file).map_err(|e| format!("Couldn't remove it. {e}"))
}

/// Reads the middle of a picture, the right way up and no larger than the window needs.
fn read(file: &Path) -> Windows<ColorImage> {
    with_imaging(|imaging| unsafe {
        let name = HSTRING::from(file);
        let decoder = imaging.CreateDecoderFromFilename(
            &name,
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        // Windows has already turned these.
        let turned = decoder.GetContainerFormat()? == GUID_ContainerFormatHeif;
        let orientation = if turned { 1 } else { orientation(&frame) };
        let sideways = orientation >= 5;

        let mut size = (0, 0);
        frame.GetSize(&mut size.0, &mut size.1)?;
        let largest = if sideways { swap(LARGEST) } else { LARGEST };
        let (cut, size) = middle(size, largest);
        let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &frame)?;
        let clipper = imaging.CreateBitmapClipper()?;
        clipper.Initialize(&pixels, &cut)?;
        let scaler = imaging.CreateBitmapScaler()?;
        scaler.Initialize(&clipper, size.0, size.1, WICBitmapInterpolationModeFant)?;
        // Turning reads down the columns, which is slow straight from a file.
        let small = imaging.CreateBitmapFromSource(&scaler, WICBitmapCacheOnLoad)?;
        let upright = imaging.CreateBitmapFlipRotator()?;
        upright.Initialize(&small, turn(orientation))?;
        // Only now, because the steps above may each put the colours in another order.
        let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPRGBA, &upright)?;

        let (width, height) = if sideways { swap(size) } else { size };
        let mut rgba = vec![0; width as usize * height as usize * 4];
        pixels.CopyPixels(std::ptr::null(), width * 4, &mut rgba)?;
        let size = [width as usize, height as usize];
        Ok(ColorImage::from_rgba_premultiplied(size, &rgba))
    })
}

/// Saves a picture as a .png file.
fn write(file: &Path, picture: &ColorImage) -> Windows<()> {
    with_imaging(|imaging| unsafe {
        let [width, height] = picture.resolution().map(|side| side as u32);
        let rgba = picture.as_raw();
        let format = &GUID_WICPixelFormat32bppPRGBA;
        let pixels = imaging.CreateBitmapFromMemory(width, height, format, width * 4, rgba)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        let pixels = WICConvertBitmapSource(&format, &pixels)?;

        let stream = imaging.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(file), GENERIC_WRITE.0)?;
        let encoder = imaging.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(width, height)?;
        frame.SetPixelFormat(&mut format)?;
        frame.WriteSource(&pixels, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    })
}

/// Runs `work` with Windows' picture reader, on any thread.
fn with_imaging<T>(work: impl FnOnce(IWICImagingFactory) -> Windows<T>) -> Windows<T> {
    unsafe {
        // Fails harmlessly where the thread has already been set up another way.
        let started = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER);
        let result = result.and_then(work);
        if started {
            CoUninitialize();
        }
        result
    }
}

/// How a camera was held, from 1 to 8 as cameras number it. 1 is upright.
fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let mut value = PROPVARIANT::default();
    let found = unsafe {
        frame
            .GetMetadataQueryReader()
            .and_then(|about| about.GetMetadataByName(w!("System.Photo.Orientation"), &mut value))
    };
    found
        .and_then(|()| u16::try_from(&value))
        .ok()
        .filter(|orientation| (1..=8).contains(orientation))
        .unwrap_or(1)
}

/// What puts a picture with this orientation upright.
fn turn(orientation: u16) -> WICBitmapTransformOptions {
    let mirrored = |turn: WICBitmapTransformOptions| {
        WICBitmapTransformOptions(turn.0 | WICBitmapTransformFlipHorizontal.0)
    };
    match orientation {
        2 => WICBitmapTransformFlipHorizontal,
        3 => WICBitmapTransformRotate180,
        4 => WICBitmapTransformFlipVertical,
        5 => mirrored(WICBitmapTransformRotate270),
        6 => WICBitmapTransformRotate90,
        7 => mirrored(WICBitmapTransformRotate90),
        8 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

fn swap((a, b): (u32, u32)) -> (u32, u32) {
    (b, a)
}

/// The largest part from the middle that has the shape of `largest`, and the size to shrink it to.
fn middle((width, height): (u32, u32), largest: (u32, u32)) -> (WICRect, (u32, u32)) {
    let scale = f64::min(
        f64::from(width) / f64::from(largest.0),
        f64::from(height) / f64::from(largest.1),
    );
    let part = |side: u32, whole: u32| ((f64::from(side) * scale).round() as u32).clamp(1, whole);
    let cut = (part(largest.0, width), part(largest.1, height));
    let place = WICRect {
        X: ((width - cut.0) / 2) as i32,
        Y: ((height - cut.1) / 2) as i32,
        Width: cut.0 as i32,
        Height: cut.1 as i32,
    };
    // Small pictures are left as they are, and stretched only when they're drawn.
    (place, if scale > 1.0 { largest } else { cut })
}

#[cfg(test)]
mod tests {
    use eframe::egui::Color32;

    use super::*;

    const RED: Color32 = Color32::from_rgb(255, 0, 0);
    const GREEN: Color32 = Color32::from_rgb(0, 255, 0);
    const BLUE: Color32 = Color32::from_rgb(0, 0, 255);
    const WHITE: Color32 = Color32::WHITE;

    /// An empty folder for one test, deleted afterwards.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("stfu-background-{id}-{name}"));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn kept(&self) -> PathBuf {
            file(&self.0.join("STFU").join("settings.json"))
        }

        fn png(&self, name: &str, picture: &ColorImage) -> PathBuf {
            let file = self.0.join(name);
            write(&file, picture).unwrap();
            file
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn picture(size: [usize; 2], color: impl Fn(usize, usize) -> Color32) -> ColorImage {
        let pixels = (0..size[0] * size[1])
            .map(|i| color(i % size[0], i / size[0]))
            .collect();
        ColorImage::new(size, pixels)
    }

    /// Red, green, blue and white quarters, in reading order.
    fn quarters(size: [usize; 2]) -> ColorImage {
        picture(size, |x, y| match (x < size[0] / 2, y < size[1] / 2) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => WHITE,
        })
    }

    /// The colours of the four quarters, in reading order.
    fn corners(picture: &ColorImage) -> [Color32; 4] {
        let [w, h] = picture.resolution();
        [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| picture[(w * x / 4, h * y / 4)])
    }

    /// An uncompressed .tif that says it was taken in the given orientation.
    fn tiff(stored: &ColorImage, orientation: u16) -> Vec<u8> {
        let [width, height] = stored.resolution().map(|side| side as u32);
        let data: Vec<u8> = stored
            .pixels()
            .iter()
            .flat_map(|p| [p.r(), p.g(), p.b()])
            .collect();
        let entries: [(u16, u16, u32, u32); 10] = [
            (256, 4, 1, width),
            (257, 4, 1, height),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 8),
            (274, 3, 1, orientation.into()),
            (277, 3, 1, 3),
            (278, 4, 1, height),
            (279, 4, 1, data.len() as u32),
        ];
        let mut file = b"II*\0".to_vec();
        file.extend((data.len() as u32 + 8).to_le_bytes());
        file.extend(&data);
        file.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            file.extend(tag.to_le_bytes());
            file.extend(kind.to_le_bytes());
            file.extend(count.to_le_bytes());
            file.extend(value.to_le_bytes());
        }
        file.extend([0; 4]);
        file
    }

    #[test]
    fn a_chosen_picture_outlives_the_original() {
        let temp = Temp::new("outlives");
        assert!(load(&temp.kept()).is_none());
        let original = temp.png("Holiday.png", &quarters([40, 60]));
        let shown = set(&temp.kept(), &original).unwrap();
        fs::remove_file(original).unwrap();

        assert_eq!(shown, quarters([40, 60]));
        assert_eq!(load(&temp.kept()).unwrap(), shown);
        remove(&temp.kept()).unwrap();
        assert!(load(&temp.kept()).is_none());
    }

    #[test]
    fn choosing_again_replaces_it_and_leaves_nothing_behind() {
        let temp = Temp::new("again");
        for color in [RED, BLUE] {
            let source = temp.png("a.png", &picture([20, 30], |_, _| color));
            set(&temp.kept(), &source).unwrap();
        }
        assert_eq!(load(&temp.kept()).unwrap()[(5, 5)], BLUE);
        let folder = temp.kept().parent().unwrap().to_owned();
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    }

    #[test]
    fn wide_pictures_show_their_middle() {
        let temp = Temp::new("wide");
        let wide = picture([4000, 300], |x, _| match x {
            1950..2050 => GREEN,
            _ => RED,
        });
        let shown = set(&temp.kept(), &temp.png("wide.png", &wide)).unwrap();
        assert_eq!(shown.resolution(), [200, 300]);
        assert_eq!(shown[(100, 150)], GREEN);
        assert_eq!([shown[(20, 150)], shown[(180, 150)]], [RED, RED]);
    }

    #[test]
    fn large_pictures_are_shrunk() {
        let temp = Temp::new("large");
        let shown = set(
            &temp.kept(),
            &temp.png("large.png", &quarters([3000, 4500])),
        );
        let shown = shown.unwrap();
        assert_eq!(shown.resolution(), [1320, 1980]);
        assert_eq!(corners(&shown), [RED, GREEN, BLUE, WHITE]);
    }

    #[test]
    fn the_smallest_picture_works() {
        let temp = Temp::new("small");
        let shown = set(
            &temp.kept(),
            &temp.png("dot.png", &picture([1, 1], |_, _| RED)),
        );
        assert_eq!(shown.unwrap().resolution(), [1, 1]);
    }

    #[test]
    fn see_through_pictures_stay_see_through() {
        let temp = Temp::new("clear");
        let half = Color32::from_rgba_premultiplied(100, 0, 0, 128);
        let clear = picture(
            [20, 30],
            |x, _| if x < 10 { Color32::TRANSPARENT } else { half },
        );
        set(&temp.kept(), &temp.png("logo.png", &clear)).unwrap();
        let shown = load(&temp.kept()).unwrap();
        assert_eq!(shown[(2, 2)], Color32::TRANSPARENT);
        assert_eq!(shown[(15, 2)].a(), 128);
        assert!(shown[(15, 2)].r().abs_diff(100) <= 1);
    }

    #[test]
    fn photos_are_shown_the_right_way_up() {
        let temp = Temp::new("turned");
        let [r, g, b, w] = [RED, GREEN, BLUE, WHITE];
        // What the camera stored for a scene whose quarters are red, green, blue and white.
        let stored = [
            [r, g, b, w],
            [g, r, w, b],
            [w, b, g, r],
            [b, w, r, g],
            [r, b, g, w],
            [g, w, r, b],
            [w, g, b, r],
            [b, r, w, g],
        ];
        for (orientation, quarters) in (1..).zip(stored) {
            let size = if orientation < 5 { [40, 60] } else { [60, 40] };
            let photo = picture(size, |x, y| {
                quarters[usize::from(x >= size[0] / 2) + 2 * usize::from(y >= size[1] / 2)]
            });
            let source = temp.0.join("photo.tif");
            fs::write(&source, tiff(&photo, orientation)).unwrap();
            let shown = set(&temp.kept(), &source).unwrap();
            assert_eq!(shown.resolution(), [40, 60], "orientation {orientation}");
            assert_eq!(corners(&shown), [r, g, b, w], "orientation {orientation}");
        }
    }

    #[test]
    fn files_that_are_not_pictures_leave_the_old_one_alone() {
        let temp = Temp::new("refused");
        let good = temp.png("good.png", &quarters([20, 30]));
        set(&temp.kept(), &good).unwrap();

        let text = temp.0.join("notes.jpg");
        fs::write(&text, "not a picture at all, just words. ".repeat(500)).unwrap();
        let empty = temp.0.join("empty.png");
        fs::write(&empty, "").unwrap();
        let start = temp.0.join("start.png");
        fs::write(&start, &fs::read(&good).unwrap()[..30]).unwrap();
        for bad in [text, empty, start, temp.0.join("missing.png")] {
            assert_eq!(set(&temp.kept(), &bad).unwrap_err(), UNREADABLE);
        }
        assert_eq!(load(&temp.kept()).unwrap(), quarters([20, 30]));
    }
}
