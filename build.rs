fn main() {
    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc");
    unsafe { std::env::set_var("PROTOC", protoc) };
    tonic_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_protos(
            &[
                "proto/processorderitem.proto",
                "proto/inventoryserviceapi.proto",
            ],
            &["proto"],
        )
        .expect("compile protobuf contracts");
}
