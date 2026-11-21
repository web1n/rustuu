fn main() {
    println!("cargo:rerun-if-changed=proto/uu.proto");
    prost_build::Config::new()
        .compile_protos(&["proto/uu.proto"], &["proto"])
        .expect("failed to compile protobuf schema");
}
