pub mod analytics;
pub mod calendar;
pub mod db;
pub mod domain;
pub mod error;
pub mod http;
pub mod mcp;
pub mod notify;

use std::sync::Arc;

use axum::{
    Router,
    http::{Uri, header},
    response::{IntoResponse, Response},
    routing::{any, get},
};
use tower_http::trace::TraceLayer;

use crate::db::Store;

static UI: include_dir::Dir<'_> = include_dir::include_dir!("$CARGO_MANIFEST_DIR/client/dist");

/// Builds the full Axum router with `/healthz`, `/api/*`, `/mcp`, and embedded SPA fallback.
pub fn app(store: &Arc<Store>) -> Router {
    let api = http::api_router(Arc::clone(store));
    let mcp_router = mcp::endpoint(store);

    Router::new()
        .route("/healthz", get(healthz))
        .route("/api", any(http::api_not_found))
        .route("/api/", any(http::api_not_found))
        .nest("/api", api)
        .merge(mcp_router)
        .fallback_service(get(ui))
        .layer(TraceLayer::new_for_http())
}

async fn ui(uri: Uri) -> Response {
    let file = UI
        .get_file(uri.path().trim_start_matches('/'))
        .unwrap_or_else(|| {
            UI.get_file("index.html")
                .expect("build requires index.html")
        });
    let content_type = mime_guess::from_path(file.path()).first_or_octet_stream();
    (
        [(header::CONTENT_TYPE, content_type.as_ref())],
        file.contents(),
    )
        .into_response()
}

async fn healthz() -> &'static str {
    "ok\n"
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{app, db::Store};

    fn test_app() -> axum::Router {
        let store = Arc::new(Store::open_in_memory().unwrap());
        app(&store)
    }

    async fn req_json(
        router: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let req_body = if let Some(v) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&v).unwrap())
        } else {
            Body::empty()
        };
        let resp = router
            .clone()
            .oneshot(builder.body(req_body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        (status, val)
    }

    #[tokio::test]
    async fn health_and_unknown_api_routes() {
        let router = test_app();
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "healthz OK");

        let (status, val) = req_json(&router, "GET", "/api/health", None).await;
        assert_eq!(status, StatusCode::OK, "api health OK");
        assert_eq!(val["status"], "ok", "api health payload");

        for uri in ["/api", "/api/", "/api/items", "/api/missing"] {
            let (status, _) = req_json(&router, "GET", uri, None).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "unknown api {uri} returns 404"
            );
        }
    }

    #[tokio::test]
    async fn invalid_inputs_return_400_invalid() {
        let router = test_app();
        let (status, val) = req_json(
            &router,
            "POST",
            "/api/accounts",
            Some(json!({"name": "", "kind": "bank"})),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "empty account name rejected"
        );
        assert_eq!(val["error"], "invalid", "error code is invalid");

        let (status, val) = req_json(
            &router,
            "POST",
            "/api/bills",
            Some(json!({"title": "Bad", "due_date": "2026-02-29", "amount_yen": 1000})),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "invalid calendar date rejected"
        );
        assert_eq!(val["error"], "invalid", "error code is invalid");

        let (status, val) = req_json(&router, "GET", "/api/summary/pl?month=2026-13", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "invalid month rejected");
        assert_eq!(val["error"], "invalid", "error code is invalid");
    }

    async fn seed_accounts_and_bill(router: &axum::Router) -> (i64, i64) {
        let (st, bank) = req_json(
            router,
            "POST",
            "/api/accounts",
            Some(json!({
                "name": "Main Bank",
                "kind": "bank",
                "institution": "Example Bank",
                "anchored_balance_yen": 100_000,
                "anchored_at": "2026-12-01",
                "funding_cutoff_days_before": 1,
                "funding_cutoff_time": "23:59",
                "retry_cutoff_time": "19:00"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "bank created");
        let bank_id = bank["id"].as_i64().unwrap();

        let (st, card) = req_json(
            router,
            "POST",
            "/api/accounts",
            Some(json!({"name": "Main Card", "kind": "credit_card"})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "card created");
        let card_id = card["id"].as_i64().unwrap();

        let (st, sec) = req_json(
            router,
            "POST",
            "/api/accounts",
            Some(json!({"name": "Brokerage", "kind": "securities", "anchored_balance_yen": 10000})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "securities account created");
        let sec_id = sec["id"].as_i64().unwrap();

        let (st, rule) = req_json(
            router,
            "POST",
            "/api/billing-rules",
            Some(json!({
                "name": "Main Card Monthly",
                "card_account_id": card_id,
                "withdrawal_account_id": bank_id,
                "closing_day": 31,
                "withdrawal_day": 27,
                "shift_to_next_business_day": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "billing rule created");
        let rule_id = rule["id"].as_i64().unwrap();

        let (st, bill) = req_json(
            router,
            "POST",
            "/api/bills",
            Some(json!({
                "title": "Card Dec Statement",
                "issuer": "Main Card",
                "billing_rule_id": rule_id,
                "due_date": "2026-12-27",
                "amount_yen": 120_000,
                "external_key": "bill:dec:1",
                "evidence_url": "https://shoebox.example/doc/42"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "bill created");
        assert_eq!(bill["effective_date"], "2026-12-28", "shifted to Monday");

        let (st, bill2) = req_json(
            router,
            "POST",
            "/api/bills",
            Some(json!({
                "title": "Card Dec Statement",
                "issuer": "Main Card",
                "billing_rule_id": rule_id,
                "due_date": "2026-12-27",
                "amount_yen": 120_000,
                "external_key": "bill:dec:1"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "bill upsert returns 200");
        assert_eq!(bill2["id"], bill["id"], "same bill id");
        (bank_id, sec_id)
    }

    async fn seed_txs_and_holdings(router: &axum::Router, bank_id: i64, sec_id: i64) {
        let (st, ingest) = req_json(
            router,
            "POST",
            "/api/transactions/ingest",
            Some(json!({
                "transactions": [
                    {
                        "account_id": bank_id,
                        "occurred_on": "2026-12-05",
                        "kind": "income",
                        "amount_yen": 50000,
                        "merchant": "Bonus",
                        "category": "賞与",
                        "external_key": "tx:1"
                    },
                    {
                        "account_id": bank_id,
                        "occurred_on": "2026-12-06",
                        "kind": "transfer",
                        "transfer_peer_account_id": sec_id,
                        "amount_yen": 60000,
                        "merchant": "To Brokerage",
                        "external_key": "tx:2"
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "ingest OK");
        assert_eq!(ingest["created"], 2, "2 created");

        let (st, trade) = req_json(
            router,
            "POST",
            "/api/holdings/trade",
            Some(json!({
                "account_id": sec_id,
                "asset_kind": "foreign_stock",
                "symbol": "VTI",
                "name": "Example ETF",
                "currency": "USD",
                "side": "buy",
                "quantity": "1.5",
                "traded_on": "2026-12-06",
                "external_key": "trade:vti:1"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "trade OK");
        assert_eq!(trade["applied"], true, "trade applied");

        let (st, _) = req_json(
            router,
            "POST",
            "/api/market-prices",
            Some(json!({
                "symbol": "VTI",
                "price": 300.0,
                "currency": "USD",
                "fx_rate_jpy": 150.0,
                "as_of": "2026-12-07"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "price upserted");
    }

    #[tokio::test]
    async fn full_crud_runway_pl_bs_export_and_notify_flow() {
        let router = test_app();
        let (bank_id, sec_id) = seed_accounts_and_bill(&router).await;
        seed_txs_and_holdings(&router, bank_id, sec_id).await;

        // 5. Runway: bank has 100k + 50k - 60k = 90k; bill is 120k -> shortfall 30k
        let (st, runway) = req_json(&router, "GET", "/api/runway", None).await;
        assert_eq!(st, StatusCode::OK, "runway OK");
        assert_eq!(
            runway["total_bank_cash_yen"], 90000,
            "bank balance after tx"
        );
        assert_eq!(runway["free_cash_yen"], -30000, "free cash is -30k");
        assert_eq!(
            runway["bank_runways"][0]["events"][0]["shortfall_yen"], 30000,
            "30k shortfall detected"
        );
        assert_eq!(
            runway["bank_runways"][0]["events"][0]["funding_deadline_at"], "2026-12-27T23:59",
            "deadline is day before 23:59"
        );

        // 6. PL excludes transfer
        let (st, pl) = req_json(&router, "GET", "/api/summary/pl?month=2026-12", None).await;
        assert_eq!(st, StatusCode::OK, "PL OK");
        assert_eq!(pl["total_income_yen"], 50000, "PL income");
        assert_eq!(
            pl["total_expense_yen"], 0,
            "transfer excluded from PL expense"
        );

        // 7. BS includes bank (90k) + sec cash (10k + 60k) + VTI (1.5 * 300 * 150 = 67500) - debt (120k)
        let (st, bs) = req_json(&router, "GET", "/api/summary/bs", None).await;
        assert_eq!(st, StatusCode::OK, "BS OK");
        assert_eq!(bs["securities_value_yen"], 137_500, "sec cash + holding");
        assert_eq!(bs["net_worth_yen"], 107_500, "net worth");

        // 8. Export JSON & CSV
        let (st, exp_json) = req_json(&router, "GET", "/api/export/json", None).await;
        assert_eq!(st, StatusCode::OK, "export json OK");
        assert_eq!(
            exp_json["accounts"].as_array().unwrap().len(),
            3,
            "3 accounts exported"
        );

        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/export/csv")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "export csv OK");
        let csv = String::from_utf8(
            to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(csv.contains("Bonus"), "CSV contains transaction");

        // 9. Notify without DISCORD_WEBHOOK_URL returns graceful skip with alerts
        let (st, notify) = req_json(&router, "POST", "/api/notify", None).await;
        assert_eq!(st, StatusCode::OK, "notify OK");
        assert_eq!(notify["sent"], false, "not sent without webhook");
        assert_eq!(
            notify["alerts"].as_array().unwrap().len(),
            1,
            "1 shortfall alert collected"
        );
    }

    #[tokio::test]
    async fn mcp_endpoint_initializes_and_lists_tools() {
        let router = test_app();
        let init = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header(header::HOST, "localhost")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(
                serde_json::to_vec(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-03-26",
                        "capabilities": {},
                        "clientInfo": {"name": "test", "version": "0.1.0"}
                    }
                }))
                .unwrap(),
            ))
            .unwrap();
        let resp = router.oneshot(init).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "MCP initialize responds 200");
        let body = String::from_utf8(
            to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            body.contains("money-ledger"),
            "MCP server info includes money-ledger"
        );
    }
}
