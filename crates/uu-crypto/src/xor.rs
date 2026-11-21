pub fn apply(data: &mut [u8], key: u8) {
    for byte in data {
        *byte ^= key;
    }
}
