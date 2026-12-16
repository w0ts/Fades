use super::*;

/// A `w` × `h` PNG of one colour.
pub fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

#[test]
fn covers_shrink_to_fit_and_never_grow() {
    assert_eq!(fitted(1000, 1000), (256, 256));
    assert_eq!(fitted(1200, 600), (256, 128));
    assert_eq!(fitted(600, 1200), (128, 256));
    assert_eq!(fitted(100, 80), (100, 80));
    assert_eq!(fitted(5000, 1), (256, 1));
}

#[test]
fn a_cover_is_stored_as_a_small_jpeg() {
    let art = art_of(&png(900, 600, [200, 30, 30])).expect("art");
    assert_eq!(&art.jpeg[..3], &[0xFF, 0xD8, 0xFF]);
    let size = |jpeg: &[u8]| {
        let back =
            image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).expect("decodes");
        (back.width(), back.height())
    };
    assert_eq!(size(&art.jpeg), (256, 171));
    assert_eq!(
        (size(&art.small), size(&art.medium)),
        ((80, 80), (240, 240))
    );
    assert!(art_of(b"not a picture").is_none());
}

#[test]
fn a_square_centres_the_whole_picture_on_black() {
    let wide = image::load_from_memory(&png(40, 20, [255, 255, 255])).expect("picture");
    let out = square(&wide, 80);
    assert_eq!(
        out.dimensions(),
        (80, 80),
        "a small picture grows to fill it"
    );
    let at = |x, y| out.get_pixel(x, y).0;
    assert_eq!((at(40, 19), at(40, 60)), ([0; 3], [0; 3]));
    assert_eq!((at(0, 20), at(79, 59)), ([255; 3], [255; 3]));
}

#[test]
fn a_cover_file_goes_only_from_inside_its_folder_on_the_key() {
    let dir = tempfile::tempdir().expect("dir");
    let key = dir.path().join("key");
    let folder = key.join("Art");
    std::fs::create_dir_all(&folder).expect("dir");
    for f in [
        key.join("other.jpg"),
        folder.join("a.jpg"),
        dir.path().join("x.jpg"),
    ] {
        std::fs::write(f, b"x").expect("write");
    }
    assert_eq!(remove_cover_file(&key, &folder, Path::new("a.jpg")), Ok(()));
    assert!(!folder.join("a.jpg").exists());
    assert_eq!(remove_cover_file(&key, &folder, Path::new("a.jpg")), Ok(()));
    assert!(remove_cover_file(&key, &folder, Path::new("../other.jpg")).is_err());
    assert!(remove_cover_file(&key, dir.path(), Path::new("x.jpg")).is_err());
    assert!(key.join("other.jpg").exists() && dir.path().join("x.jpg").exists());
    // A folder in the file's place cannot be deleted as one: said, not swallowed.
    std::fs::create_dir(folder.join("b.jpg")).expect("dir");
    assert!(remove_cover_file(&key, &folder, Path::new("b.jpg")).is_err());
}

#[test]
fn a_gallery_keeps_each_picture_once() {
    let mut g = Gallery::default();
    let red = png(10, 10, [255, 0, 0]);
    let blue = png(10, 10, [0, 0, 255]);
    assert_eq!(g.add(&red), Some(0));
    assert_eq!(g.add(&blue), Some(1));
    assert_eq!(g.add(&red), Some(0));
    assert_eq!(g.add(b"junk"), None);
    assert_eq!(g.add(b"junk"), None);
    assert_eq!(g.arts.len(), 2);
    assert_eq!(g.arts[0].hash, hash_of(&red));
}
