//! HTTP API routes for money-ledger.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    db::{BillFilter, Store, TransactionFilter},
    domain::{
        BalanceAnchorUpdate, BillStatus, HoldingTrade, ImportProvider, NewAccount,
        NewAccountMapping, NewBill, NewBillingRule, NewCategoryRule, NewHolding, NewTransaction,
        PatchAccount, PatchBill, PatchBillingRule, PatchHolding, PatchTransaction,
        ResolveReviewRequest, TransactionKind, TransactionStatus, UpsertMarketPrice,
    },
    error::Error,
    notify::{NotifyRequest, send_notifications},
};

const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;

pub type AppState = Arc<Store>;

/// JSON extractor that converts deserialization rejections into `400 invalid`.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Error;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(val)) => Ok(Self(val)),
            Err(rejection) => Err(Error::Invalid(rejection.body_text())),
        }
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
}

#[derive(Deserialize)]
struct BillsQuery {
    status: Option<String>,
    withdrawal_account_id: Option<i64>,
    q: Option<String>,
}

#[derive(Deserialize)]
struct TransactionsQuery {
    account_id: Option<i64>,
    kind: Option<String>,
    status: Option<String>,
    month: Option<String>,
    q: Option<String>,
}

#[derive(Deserialize)]
struct PlQuery {
    month: String,
}

#[derive(Deserialize)]
struct MappingQuery {
    provider: Option<String>,
}

#[derive(Deserialize, Default)]
struct ImportQuery {
    #[serde(default)]
    dry_run: bool,
    filename: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum IngestPayload {
    Wrapped { transactions: Vec<NewTransaction> },
    Many(Vec<NewTransaction>),
    One(Box<NewTransaction>),
}

pub fn api_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(api_health))
        .route("/accounts", get(list_accounts).post(create_account))
        .route(
            "/accounts/{id}",
            get(get_account)
                .patch(update_account)
                .delete(delete_account),
        )
        .route("/accounts/{id}/balance", post(update_account_balance))
        .route(
            "/billing-rules",
            get(list_billing_rules).post(create_billing_rule),
        )
        .route(
            "/billing-rules/{id}",
            patch(update_billing_rule).delete(delete_billing_rule),
        )
        .route("/bills", get(list_bills).post(upsert_bill))
        .route("/bills/{id}", patch(update_bill).delete(delete_bill))
        .route(
            "/transactions",
            get(list_transactions).post(upsert_transaction),
        )
        .route("/transactions/ingest", post(ingest_transactions))
        .route(
            "/transactions/{id}",
            get(get_transaction)
                .patch(update_transaction)
                .delete(delete_transaction),
        )
        .route("/transactions/{id}/resolve", post(resolve_review))
        .route("/reconciliation/reviews", get(list_review_items))
        .route(
            "/account-mappings",
            get(list_account_mappings).post(upsert_account_mapping),
        )
        .route("/account-mappings/{id}", delete(delete_account_mapping))
        .route(
            "/import/moneytree",
            post(import_moneytree).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES)),
        )
        .route(
            "/import/moneyforward",
            post(import_moneyforward).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES)),
        )
        .route(
            "/category-rules",
            get(list_category_rules).post(create_category_rule),
        )
        .route("/category-rules/{id}", delete(delete_category_rule))
        .route("/holdings", get(list_holdings).post(create_holding))
        .route("/holdings/trade", post(apply_holding_trade))
        .route(
            "/holdings/{id}",
            get(get_holding)
                .patch(update_holding)
                .delete(delete_holding),
        )
        .route(
            "/market-prices",
            get(list_market_prices).post(upsert_market_price),
        )
        .route("/runway", get(get_runway))
        .route("/summary/pl", get(get_summary_pl))
        .route("/summary/bs", get(get_summary_bs))
        .route("/export/json", get(export_json))
        .route("/export/csv", get(export_csv))
        .route("/notify", post(notify))
        .fallback(api_not_found)
        .with_state(state)
}

async fn api_health() -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok" })
}

pub async fn api_not_found() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": "not_found", "message": "API route not found"})),
    )
}

async fn list_accounts(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let items = store.list_accounts()?;
    Ok(Json(json!(items)))
}

async fn get_account(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, Error> {
    let item = store.get_account(id)?;
    Ok(Json(json!(item)))
}

async fn create_account(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewAccount>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let item = store.create_account(&input)?;
    Ok((StatusCode::CREATED, Json(json!(item))))
}

async fn update_account(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(patch): ApiJson<PatchAccount>,
) -> Result<Json<Value>, Error> {
    let item = store.update_account(id, &patch)?;
    Ok(Json(json!(item)))
}

async fn update_account_balance(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(update): ApiJson<BalanceAnchorUpdate>,
) -> Result<Json<Value>, Error> {
    let item = store.update_account_balance(id, &update)?;
    Ok(Json(json!(item)))
}

async fn delete_account(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_account(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_billing_rules(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let items = store.list_billing_rules()?;
    Ok(Json(json!(items)))
}

async fn create_billing_rule(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewBillingRule>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let item = store.create_billing_rule(&input)?;
    Ok((StatusCode::CREATED, Json(json!(item))))
}

async fn update_billing_rule(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(patch): ApiJson<PatchBillingRule>,
) -> Result<Json<Value>, Error> {
    let item = store.update_billing_rule(id, &patch)?;
    Ok(Json(json!(item)))
}

async fn delete_billing_rule(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_billing_rule(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_bills(
    State(store): State<AppState>,
    Query(q): Query<BillsQuery>,
) -> Result<Json<Value>, Error> {
    let status = match q.status.as_deref() {
        Some(s) if !s.is_empty() => Some(BillStatus::parse(s).map_err(Error::Invalid)?),
        _ => None,
    };
    let filter = BillFilter {
        status,
        withdrawal_account_id: q.withdrawal_account_id,
        query: q.q,
    };
    let items = store.list_bills(&filter)?;
    Ok(Json(json!(items)))
}

async fn upsert_bill(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewBill>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let (item, created) = store.upsert_bill(&input)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!(item))))
}

async fn update_bill(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(patch): ApiJson<PatchBill>,
) -> Result<Json<Value>, Error> {
    let item = store.update_bill(id, &patch)?;
    Ok(Json(json!(item)))
}

async fn delete_bill(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_bill(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_transactions(
    State(store): State<AppState>,
    Query(q): Query<TransactionsQuery>,
) -> Result<Json<Value>, Error> {
    let kind = match q.kind.as_deref() {
        Some(s) if !s.is_empty() => Some(TransactionKind::parse(s).map_err(Error::Invalid)?),
        _ => None,
    };
    let status = match q.status.as_deref() {
        Some(s) if !s.is_empty() => Some(TransactionStatus::parse(s).map_err(Error::Invalid)?),
        _ => None,
    };
    let filter = TransactionFilter {
        account_id: q.account_id,
        kind,
        status,
        month: q.month.filter(|m| !m.is_empty()),
        query: q.q,
    };
    let items = store.list_transactions(&filter)?;
    Ok(Json(json!(items)))
}

async fn get_transaction(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, Error> {
    let item = store.get_transaction(id)?;
    Ok(Json(json!(item)))
}

async fn upsert_transaction(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewTransaction>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let (item, created) = store.upsert_transaction(&input)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!(item))))
}

async fn ingest_transactions(
    State(store): State<AppState>,
    ApiJson(payload): ApiJson<IngestPayload>,
) -> Result<Json<Value>, Error> {
    let items = match payload {
        IngestPayload::Wrapped { transactions } | IngestPayload::Many(transactions) => transactions,
        IngestPayload::One(tx) => vec![*tx],
    };
    let res = store.ingest_transactions(&items)?;
    Ok(Json(json!(res)))
}

async fn update_transaction(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(patch): ApiJson<PatchTransaction>,
) -> Result<Json<Value>, Error> {
    let item = store.update_transaction(id, &patch)?;
    Ok(Json(json!(item)))
}

async fn delete_transaction(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_transaction(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_category_rules(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let items = store.list_category_rules()?;
    Ok(Json(json!(items)))
}

async fn create_category_rule(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewCategoryRule>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let item = store.create_category_rule(&input)?;
    Ok((StatusCode::CREATED, Json(json!(item))))
}

async fn delete_category_rule(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_category_rule(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_holdings(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let items = store.list_holdings()?;
    Ok(Json(json!(items)))
}

async fn get_holding(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, Error> {
    let item = store.get_holding(id)?;
    Ok(Json(json!(item)))
}

async fn create_holding(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewHolding>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let item = store.create_holding(&input)?;
    Ok((StatusCode::CREATED, Json(json!(item))))
}

async fn update_holding(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(patch): ApiJson<PatchHolding>,
) -> Result<Json<Value>, Error> {
    let item = store.update_holding(id, &patch)?;
    Ok(Json(json!(item)))
}

async fn delete_holding(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_holding(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn apply_holding_trade(
    State(store): State<AppState>,
    ApiJson(trade): ApiJson<HoldingTrade>,
) -> Result<Json<Value>, Error> {
    let res = store.apply_holding_trade(&trade)?;
    Ok(Json(json!(res)))
}

async fn list_market_prices(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let items = store.list_market_prices()?;
    Ok(Json(json!(items)))
}

async fn upsert_market_price(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<UpsertMarketPrice>,
) -> Result<Json<Value>, Error> {
    let item = store.upsert_market_price(&input)?;
    Ok(Json(json!(item)))
}

async fn get_runway(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let report = store.runway()?;
    Ok(Json(json!(report)))
}

async fn get_summary_pl(
    State(store): State<AppState>,
    Query(q): Query<PlQuery>,
) -> Result<Json<Value>, Error> {
    let summary = store.summary_pl(&q.month)?;
    Ok(Json(json!(summary)))
}

async fn get_summary_bs(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let summary = store.summary_bs()?;
    Ok(Json(json!(summary)))
}

async fn export_json(State(store): State<AppState>) -> Result<Response, Error> {
    let snapshot = store.export_json()?;
    let body = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| Error::Internal(format!("serialize error: {e}")))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"money-ledger-export.json\"",
            ),
        ],
        body,
    )
        .into_response())
}

async fn export_csv(State(store): State<AppState>) -> Result<Response, Error> {
    let csv = store.export_csv()?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"money-ledger-transactions.csv\"",
            ),
        ],
        csv,
    )
        .into_response())
}

async fn notify(
    State(store): State<AppState>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Error> {
    let req: NotifyRequest = if body.is_empty() {
        NotifyRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| Error::Invalid(e.to_string()))?
    };
    let runway = store.runway()?;
    let result = send_notifications(&runway, req.free_cash_threshold_yen).await?;
    Ok(Json(json!(result)))
}

async fn list_account_mappings(
    State(store): State<AppState>,
    Query(q): Query<MappingQuery>,
) -> Result<Json<Value>, Error> {
    let provider = match q.provider.as_deref() {
        Some(s) if !s.is_empty() => Some(ImportProvider::parse(s).map_err(Error::Invalid)?),
        _ => None,
    };
    let items = store.list_account_mappings(provider)?;
    Ok(Json(json!(items)))
}

async fn upsert_account_mapping(
    State(store): State<AppState>,
    ApiJson(input): ApiJson<NewAccountMapping>,
) -> Result<Json<Value>, Error> {
    let item = store.upsert_account_mapping(&input)?;
    Ok(Json(json!(item)))
}

async fn delete_account_mapping(
    State(store): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    store.delete_account_mapping(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_review_items(State(store): State<AppState>) -> Result<Json<Value>, Error> {
    let items = store.list_review_items()?;
    Ok(Json(json!(items)))
}

async fn resolve_review(
    State(store): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(req): ApiJson<ResolveReviewRequest>,
) -> Result<Json<Value>, Error> {
    let item = store.resolve_review(id, &req)?;
    Ok(Json(json!(item)))
}

async fn import_moneytree(
    State(store): State<AppState>,
    Query(q): Query<ImportQuery>,
    req: Request,
) -> Result<Json<Value>, Error> {
    handle_statement_import(store, ImportProvider::Moneytree, q, req).await
}

async fn import_moneyforward(
    State(store): State<AppState>,
    Query(q): Query<ImportQuery>,
    req: Request,
) -> Result<Json<Value>, Error> {
    handle_statement_import(store, ImportProvider::Moneyforward, q, req).await
}

async fn handle_statement_import(
    store: AppState,
    provider: ImportProvider,
    query: ImportQuery,
    req: Request,
) -> Result<Json<Value>, Error> {
    let is_multipart = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("multipart/form-data"));

    let (bytes, filename, dry_run) = if is_multipart {
        let mut multipart = Multipart::from_request(req, &())
            .await
            .map_err(|e| Error::Invalid(format!("invalid multipart upload: {e}")))?;
        let mut file_bytes: Option<Vec<u8>> = None;
        let mut file_name = query.filename;
        let mut dry_run = query.dry_run;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| Error::Invalid(format!("failed reading multipart field: {e}")))?
        {
            match field.name() {
                Some("file") => {
                    if let Some(name) = field.file_name() {
                        file_name = Some(name.to_owned());
                    }
                    let data = field
                        .bytes()
                        .await
                        .map_err(|e| Error::Invalid(format!("failed reading file bytes: {e}")))?;
                    if data.len() > MAX_IMPORT_BYTES {
                        return Err(Error::Invalid(
                            "uploaded file exceeds 16 MiB limit".to_owned(),
                        ));
                    }
                    file_bytes = Some(data.to_vec());
                }
                Some("dry_run") => {
                    let val = field
                        .text()
                        .await
                        .map_err(|e| Error::Invalid(format!("invalid dry_run field: {e}")))?;
                    dry_run = matches!(val.trim().to_ascii_lowercase().as_str(), "true" | "1");
                }
                _ => {}
            }
        }
        let bytes = file_bytes
            .ok_or_else(|| Error::Invalid("missing 'file' field in multipart upload".to_owned()))?;
        (bytes, file_name, dry_run)
    } else {
        let data = axum::body::to_bytes(req.into_body(), MAX_IMPORT_BYTES)
            .await
            .map_err(|e| Error::Invalid(format!("failed reading upload body: {e}")))?;
        (data.to_vec(), query.filename, query.dry_run)
    };

    let report = store.import_statement(provider, &bytes, filename.as_deref(), dry_run)?;
    Ok(Json(json!(report)))
}
