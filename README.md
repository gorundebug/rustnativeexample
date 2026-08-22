# Rust native example

Direct Axum + Tonic implementation of the example business path, without
ServiceLib. It keeps the same mimalloc allocator as the generated example and
processes items within each order sequentially.

```sh
docker compose up --build
```
