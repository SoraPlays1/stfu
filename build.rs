//! Gives the .exe its icon and the details Windows shows under Properties.

#[path = "src/icon.rs"]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("stfu.ico");
    std::fs::write(&path, ico(&[16, 20, 24, 32, 48, 64, 128])).unwrap();
    winresource::WindowsResource::new()
        .set_icon(path.to_str().unwrap())
        .set("ProductName", "STFU")
        .set("FileDescription", "STFU")
        .compile()
        .unwrap();
}

/// Packs the icon at several sizes into one .ico file.
fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|&size| bitmap(size)).collect();
    let mut file = Vec::new();
    for value in [0, 1, sizes.len() as u16] {
        file.extend(value.to_le_bytes());
    }
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (size, image) in sizes.iter().zip(&images) {
        file.extend([*size as u8, *size as u8, 0, 0]);
        file.extend(1u16.to_le_bytes());
        file.extend(32u16.to_le_bytes());
        file.extend((image.len() as u32).to_le_bytes());
        file.extend(offset.to_le_bytes());
        offset += image.len() as u32;
    }
    file.extend(images.concat());
    file
}

fn bitmap(size: u32) -> Vec<u8> {
    let mut image = Vec::new();
    image.extend(40u32.to_le_bytes());
    image.extend(size.to_le_bytes());
    // Counts the colours and the old-style mask below as two stacked images.
    image.extend((size * 2).to_le_bytes());
    image.extend(1u16.to_le_bytes());
    image.extend(32u16.to_le_bytes());
    image.extend([0; 24]);
    let pixels = icon::rgba(size, false);
    for row in pixels.chunks((size * 4) as usize).rev() {
        for p in row.chunks(4) {
            image.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    image.extend(vec![0; (mask_row * size) as usize]);
    image
}
