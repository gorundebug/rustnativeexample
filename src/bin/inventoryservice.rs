use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::atomic::{AtomicI32, Ordering},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::Request as AxumRequest,
    middleware::{self, Next},
    response::Response as AxumResponse,
    routing::get,
};
use rustnativeexample::{
    env_duration,
    inventoryserviceapi::inventory_service_api_server::{
        InventoryServiceApi, InventoryServiceApiServer,
    },
    processorderitem::{ProcessOrderItemRequest, ProcessOrderItemResponse},
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tonic::{Request, Response, Status, service::Interceptor, transport::Server};

#[derive(Clone, Copy)]
struct BenchmarkGrpcInterceptor;

impl Interceptor for BenchmarkGrpcInterceptor {
    fn call(&mut self, request: Request<()>) -> Result<Request<()>, Status> {
        Ok(request)
    }
}

async fn benchmark_http_middleware(request: AxumRequest, next: Next) -> AxumResponse {
    next.run(request).await
}

struct Inventory {
    stock: HashMap<String, AtomicI32>,
    delay: Duration,
}

#[tonic::async_trait]
impl InventoryServiceApi for Inventory {
    async fn process_order_item(
        &self,
        request: Request<ProcessOrderItemRequest>,
    ) -> Result<Response<ProcessOrderItemResponse>, Status> {
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        let request = request.into_inner();
        let (available, reserved) = reserve(self.stock.get(&request.sku), request.quantity);
        Ok(Response::new(ProcessOrderItemResponse {
            available_qty: if reserved {
                request.quantity
            } else {
                available
            },
            reserved,
            status: if reserved {
                "CONFIRMED"
            } else {
                "OUT_OF_STOCK"
            }
            .to_owned(),
        }))
    }
}

async fn status() -> Json<Value> {
    Json(json!({"service": "inventoryservice", "status": "ok"}))
}

async fn metrics() -> &'static str {
    "# No ServiceLib runtime metrics in the native baseline.\n"
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let delay = env_duration("INVENTORY_SERVICE_RESPONSE_DELAY", Duration::ZERO)?;
    let inventory = Inventory {
        stock: HashMap::from([
            ("SKU-001".to_owned(), AtomicI32::new(100)),
            ("SKU-002".to_owned(), AtomicI32::new(50)),
            ("SKU-003".to_owned(), AtomicI32::new(25)),
        ]),
        delay,
    };
    let grpc_addr: SocketAddr = format!(
        "{}:{}",
        std::env::var("INVENTORY_SERVICE_GRPC_HOST").unwrap_or_else(|_| "0.0.0.0".to_owned()),
        std::env::var("INVENTORY_SERVICE_GRPC_PORT").unwrap_or_else(|_| "9202".to_owned())
    )
    .parse()?;
    let http_addr = format!(
        "{}:{}",
        std::env::var("INVENTORY_SERVICE_HTTP_HOST").unwrap_or_else(|_| "0.0.0.0".to_owned()),
        std::env::var("INVENTORY_SERVICE_HTTP_PORT").unwrap_or_else(|_| "9092".to_owned())
    );
    let listener = TcpListener::bind(http_addr).await?;
    let app = Router::new()
        .route("/status/data", get(status))
        .route("/metrics", get(metrics))
        .layer(middleware::from_fn(benchmark_http_middleware));

    tokio::select! {
        result = Server::builder()
            .add_service(InventoryServiceApiServer::with_interceptor(inventory, BenchmarkGrpcInterceptor))
            .serve(grpc_addr) => result?,
        result = axum::serve(listener, app) => result?,
        _ = tokio::signal::ctrl_c() => {},
    }
    Ok(())
}

fn reserve(stock: Option<&AtomicI32>, quantity: i32) -> (i32, bool) {
    let Some(stock) = stock else {
        return (0, false);
    };
    let mut available = stock.load(Ordering::Relaxed);
    while available >= quantity {
        match stock.compare_exchange_weak(
            available,
            available - quantity,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return (quantity, true),
            Err(actual) => available = actual,
        }
    }
    (available, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_is_atomic_and_never_overdraws() {
        let stock = AtomicI32::new(100);
        std::thread::scope(|scope| {
            for _ in 0..200 {
                scope.spawn(|| {
                    reserve(Some(&stock), 1);
                });
            }
        });
        assert_eq!(stock.load(Ordering::Relaxed), 0);
    }
}
