use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Request as AxumRequest, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response as AxumResponse},
    routing::{get, post},
};
use chrono::Utc;
use rustnativeexample::{
    env_duration, inventoryserviceapi::inventory_service_api_client::InventoryServiceApiClient,
    processorderitem::ProcessOrderItemRequest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tonic::{
    Request, Status,
    service::{Interceptor, interceptor::InterceptedService},
    transport::{Channel, Endpoint},
};
use uuid::Uuid;

#[derive(Deserialize)]
struct OrderRequest {
    items: Vec<RequestItem>,
}

#[derive(Deserialize)]
struct RequestItem {
    #[serde(alias = "itemId")]
    item_id: String,
    sku: String,
    quantity: i32,
    #[serde(default, alias = "unitPrice")]
    unit_price: f64,
}

#[derive(Serialize)]
struct OrderResponse {
    order_id: String,
    status: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    confirmed_items: Vec<ResponseItem>,
    total_amount: f64,
    processed_at: String,
}

#[derive(Serialize)]
struct ResponseItem {
    item_id: String,
    sku: String,
    available_qty: i32,
    reserved: bool,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

struct ItemResult {
    response: ResponseItem,
    requested_qty: i32,
    unit_price: f64,
}

#[derive(Clone, Copy)]
struct BenchmarkGrpcInterceptor;

impl Interceptor for BenchmarkGrpcInterceptor {
    fn call(&mut self, request: Request<()>) -> Result<Request<()>, Status> {
        Ok(request)
    }
}

type InventoryClient =
    InventoryServiceApiClient<InterceptedService<Channel, BenchmarkGrpcInterceptor>>;

struct AppState {
    clients: Vec<InventoryClient>,
    next: AtomicUsize,
    timeout: Duration,
    soft_timeout: Duration,
}

impl AppState {
    fn client(&self) -> InventoryClient {
        let index = self.next.fetch_add(1, Ordering::Relaxed) % self.clients.len();
        self.clients[index].clone()
    }
}

async fn benchmark_http_middleware(request: AxumRequest, next: Next) -> AxumResponse {
    next.run(request).await
}

async fn process_order(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<OrderRequest>,
) -> impl IntoResponse {
    if request.items.is_empty() {
        return (StatusCode::BAD_REQUEST, "items must not be empty\n").into_response();
    }
    if request.items.iter().any(|item| item.quantity <= 0) {
        return (StatusCode::BAD_REQUEST, "all quantities must be positive\n").into_response();
    }
    let order_id = headers
        .get("X-Request-ID")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let original_total = request
        .items
        .iter()
        .map(|item| item.unit_price * f64::from(item.quantity))
        .sum();

    let processing = async {
        let mut results = Vec::with_capacity(request.items.len());
        for item in request.items {
            results.push(process_item(&state, &order_id, item).await);
        }
        results
    };
    let results = match tokio::time::timeout(state.soft_timeout, processing).await {
        Ok(results) => results,
        Err(_) => {
            return Json(OrderResponse {
                order_id,
                status: "TIMED_OUT".to_owned(),
                confirmed_items: vec![],
                total_amount: original_total,
                processed_at: Utc::now().to_rfc3339(),
            })
            .into_response();
        }
    };
    let status = if results.iter().all(|item| item.response.reserved) {
        "CONFIRMED"
    } else {
        "PARTIALLY_CONFIRMED"
    };
    let total_amount = results
        .iter()
        .map(|item| item.unit_price * f64::from(item.requested_qty))
        .sum();
    Json(OrderResponse {
        order_id,
        status: status.to_owned(),
        confirmed_items: results.into_iter().map(|item| item.response).collect(),
        total_amount,
        processed_at: Utc::now().to_rfc3339(),
    })
    .into_response()
}

async fn process_item(state: &AppState, order_id: &str, item: RequestItem) -> ItemResult {
    let mut client = state.client();
    let request = ProcessOrderItemRequest {
        order_id: order_id.to_owned(),
        item_id: item.item_id.clone(),
        sku: item.sku.clone(),
        quantity: item.quantity,
    };
    let rpc = tokio::time::timeout(state.timeout, client.process_order_item(request)).await;
    let response = match rpc {
        Ok(Ok(response)) => {
            let response = response.into_inner();
            ResponseItem {
                item_id: item.item_id,
                sku: item.sku,
                available_qty: response.available_qty,
                reserved: response.reserved,
                status: response.status,
                error: None,
            }
        }
        Ok(Err(error)) => processing_error(item.item_id, item.sku, error.to_string()),
        Err(error) => processing_error(item.item_id, item.sku, error.to_string()),
    };
    ItemResult {
        response,
        requested_qty: item.quantity,
        unit_price: item.unit_price,
    }
}

fn processing_error(item_id: String, sku: String, error: String) -> ResponseItem {
    ResponseItem {
        item_id,
        sku,
        available_qty: 0,
        reserved: false,
        status: "PROCESSING_ERROR".to_owned(),
        error: Some(error),
    }
}

async fn status() -> Json<Value> {
    Json(json!({"service": "orderservice", "status": "ok"}))
}

async fn metrics() -> &'static str {
    "# No ServiceLib runtime metrics in the native baseline.\n"
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = std::env::var("INVENTORY_SERVICE_API_ADDRESS")
        .unwrap_or_else(|_| "inventoryservice:9202".to_owned());
    let count: usize = std::env::var("INVENTORY_SERVICE_API_CONNECTIONS_COUNT")
        .unwrap_or_else(|_| "1".to_owned())
        .parse()?;
    if count == 0 {
        return Err("INVENTORY_SERVICE_API_CONNECTIONS_COUNT must be positive".into());
    }
    let timeout = env_duration("ORDER_SERVICE_REQUEST_TIMEOUT", Duration::from_secs(5))?;
    let margin = env_duration("ORDER_SERVICE_SOFT_DEADLINE_MARGIN", Duration::from_secs(1))?;
    let soft_timeout = timeout
        .checked_sub(margin)
        .ok_or("soft deadline margin must not exceed request timeout")?;
    let endpoint = Endpoint::from_shared(format!("http://{address}"))?;
    let clients = (0..count)
        .map(|_| {
            InventoryServiceApiClient::with_interceptor(
                endpoint.connect_lazy(),
                BenchmarkGrpcInterceptor,
            )
        })
        .collect();
    let state = Arc::new(AppState {
        clients,
        next: AtomicUsize::new(0),
        timeout,
        soft_timeout,
    });
    let app = Router::new()
        .route("/v1/processorder", post(process_order))
        .route("/status/data", get(status))
        .route("/metrics", get(metrics))
        .with_state(state)
        .layer(middleware::from_fn(benchmark_http_middleware));
    let address = format!(
        "{}:{}",
        std::env::var("ORDER_SERVICE_HTTP_HOST").unwrap_or_else(|_| "0.0.0.0".to_owned()),
        std::env::var("ORDER_SERVICE_HTTP_PORT").unwrap_or_else(|_| "9091".to_owned())
    );
    let listener = TcpListener::bind(address).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
