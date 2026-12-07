//! Real-browser E2E tests against the real `money-ledger` binary using one shared
//! `chrome-headless-shell` process and isolated `BrowserContext`s.
#![allow(clippy::unwrap_used)]

use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Instant};

use serde_json::{Value, json};
use tokio::sync::Semaphore;

use browser::{Browser, Page};
use server::Server;

#[path = "support/browser.rs"]
mod browser;
#[path = "support/cdp.rs"]
mod cdp;
#[path = "support/server.rs"]
mod server;

const CONCURRENCY: usize = 3;

type Run = Pin<Box<dyn Future<Output = ()> + Send>>;
type Test = (&'static str, fn(Arc<Page>, Arc<Server>) -> Run);

macro_rules! test {
    ($title:literal, $test:ident) => {
        ($title, |page, server| Box::pin($test(page, server)))
    };
}

const TESTS: &[Test] = &[
    test!(
        "runway and tabs fit 1440x900 dark and light without horizontal overflow",
        layout_1440x900
    ),
    test!(
        "runway and tabs fit 375x812 dark and light without horizontal overflow",
        layout_375x812
    ),
    test!(
        "runway and tabs fit 320x640 dark and light with keyboard navigation",
        layout_320x640_and_keyboard
    ),
];

fn screenshot_dir() -> Option<PathBuf> {
    std::env::var("CAPTURE_SCREENSHOTS_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

async fn seed_accounts(client: &reqwest::Client, server: &Server) -> (i64, i64, i64, i64) {
    let bank: Value = client
        .post(server.url("/api/accounts"))
        .json(&json!({
            "name": "メイン銀行",
            "kind": "bank",
            "institution": "サンプル銀行",
            "anchored_balance_yen": 120_000,
            "anchored_at": "2026-12-01",
            "funding_cutoff_days_before": 1,
            "funding_cutoff_time": "23:59",
            "retry_cutoff_time": "19:00"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bank_id = bank["id"].as_i64().unwrap();

    let card: Value = client
        .post(server.url("/api/accounts"))
        .json(&json!({
            "name": "メインカード",
            "kind": "credit_card",
            "institution": "サンプルカード"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let card_id = card["id"].as_i64().unwrap();

    let sec: Value = client
        .post(server.url("/api/accounts"))
        .json(&json!({
            "name": "証券口座",
            "kind": "securities",
            "institution": "サンプル証券",
            "anchored_balance_yen": 30000,
            "anchored_at": "2026-12-01"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sec_id = sec["id"].as_i64().unwrap();

    let rule: Value = client
        .post(server.url("/api/billing-rules"))
        .json(&json!({
            "name": "メインカード 27日引落",
            "card_account_id": card_id,
            "withdrawal_account_id": bank_id,
            "closing_day": 31,
            "withdrawal_day": 27,
            "shift_to_next_business_day": true,
            "default_category": "日用品"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rule_id = rule["id"].as_i64().unwrap();
    (bank_id, card_id, sec_id, rule_id)
}

async fn seed_import_review(client: &reqwest::Client, server: &Server, card_id: i64) {
    let _ = client
        .post(server.url("/api/account-mappings"))
        .json(&json!({
            "provider": "moneytree",
            "external_account_key": "サンプルカード / メインカード",
            "account_id": card_id
        }))
        .send()
        .await
        .unwrap();

    let mt_csv = "日付,金額,内容,金融機関,口座,カテゴリ\n\
                  2026-12-07,-10300,海外オンラインストア,サンプルカード,メインカード,通信費\n";
    let _ = client
        .post(server.url("/api/import/moneytree?filename=e2e.csv"))
        .header("Content-Type", "text/csv")
        .body(mt_csv)
        .send()
        .await
        .unwrap();
}

async fn seed_fictional_data(server: &Server) {
    let client = reqwest::Client::new();
    let (bank_id, card_id, sec_id, rule_id) = seed_accounts(&client, server).await;

    let _ = client
        .post(server.url("/api/bills"))
        .json(&json!({
            "title": "メインカード 12月請求",
            "issuer": "サンプルカード",
            "billing_rule_id": rule_id,
            "due_date": "2026-12-27",
            "amount_yen": 145_000,
            "external_key": "e2e:bill:1",
            "evidence_url": "https://shoebox.example/doc/101"
        }))
        .send()
        .await
        .unwrap();

    let _ = client
        .post(server.url("/api/transactions/ingest"))
        .json(&json!({
            "transactions": [
                {
                    "account_id": bank_id,
                    "occurred_on": "2026-12-05",
                    "kind": "income",
                    "amount_yen": 280_000,
                    "merchant": "サンプル給与",
                    "category": "給与",
                    "external_key": "e2e:tx:1"
                },
                {
                    "account_id": card_id,
                    "occurred_on": "2026-12-06",
                    "kind": "expense",
                    "amount_yen": 6800,
                    "status": "tentative",
                    "merchant": "サンプルスーパー",
                    "category": "食費",
                    "external_key": "e2e:tx:2"
                },
                {
                    "account_id": card_id,
                    "occurred_on": "2026-12-06",
                    "kind": "expense",
                    "amount_yen": 10000,
                    "status": "tentative",
                    "merchant": "Visa加盟店",
                    "category": "未分類",
                    "memo": "外貨仮売上",
                    "external_key": "e2e:tx:fx"
                }
            ]
        }))
        .send()
        .await
        .unwrap();

    seed_import_review(&client, server, card_id).await;

    let _ = client
        .post(server.url("/api/holdings/trade"))
        .json(&json!({
            "account_id": sec_id,
            "asset_kind": "foreign_stock",
            "symbol": "VTI",
            "name": "サンプル全米株式ETF",
            "currency": "USD",
            "side": "buy",
            "quantity": "3.5",
            "traded_on": "2026-12-05",
            "external_key": "e2e:trade:1"
        }))
        .send()
        .await
        .unwrap();

    let _ = client
        .post(server.url("/api/market-prices"))
        .json(&json!({
            "symbol": "VTI",
            "price": 300.0,
            "currency": "USD",
            "fx_rate_jpy": 150.0,
            "as_of": "2026-12-07"
        }))
        .send()
        .await
        .unwrap();
}

async fn check_viewport(page: &Page, server: &Server, width: u32, height: u32, theme: &str) {
    page.look(theme, width, height).await;
    page.open(&server.url("/")).await;
    page.until(
        &format!("{width}x{height} {theme}: app ready"),
        "return document.querySelector('main')?.dataset.state === 'ready';",
        Value::Null,
    )
    .await;

    let metrics = page
        .js(
            "const header = document.querySelector('header').getBoundingClientRect(); \
             return { \
               scrollWidth: document.documentElement.scrollWidth, \
               innerWidth: window.innerWidth, \
               headerHeight: header.height \
             };",
            Value::Null,
        )
        .await;
    let sw = metrics["scrollWidth"].as_u64().unwrap();
    let iw = metrics["innerWidth"].as_u64().unwrap();
    let hh = metrics["headerHeight"].as_f64().unwrap();
    assert!(
        sw <= iw,
        "{width}x{height} {theme}: horizontal overflow scrollWidth={sw} > innerWidth={iw}"
    );
    assert!(
        hh <= 49.0,
        "{width}x{height} {theme}: header height {hh} exceeds 48px budget"
    );

    if let Some(dir) = screenshot_dir() {
        page.screenshot(&dir.join(format!("runway-{width}x{height}-{theme}.png")))
            .await;
    }

    // Visit all tabs and verify zero horizontal overflow on each
    for tab_id in ["tab-ledger", "tab-import", "tab-manage", "tab-reports"] {
        page.js(
            "document.getElementById(arguments[0]).click();",
            json!([tab_id]),
        )
        .await;
        page.until(
            &format!("{width}x{height} {theme}: {tab_id} selected"),
            "return document.getElementById(arguments[0]).getAttribute('aria-selected') === 'true';",
            json!([tab_id]),
        )
        .await;
        let overflow = page
            .js(
                "return document.documentElement.scrollWidth <= window.innerWidth;",
                Value::Null,
            )
            .await;
        assert_eq!(
            overflow,
            Value::Bool(true),
            "{width}x{height} {theme} {tab_id}: horizontal overflow detected"
        );
        if let Some(dir) = screenshot_dir()
            && (tab_id == "tab-import" || (width == 1440 && theme == "dark"))
        {
            page.screenshot(&dir.join(format!("{tab_id}-{width}x{height}-{theme}.png")))
                .await;
        }
    }
}

async fn layout_1440x900(page: Arc<Page>, server: Arc<Server>) {
    for theme in ["dark", "light"] {
        check_viewport(&page, &server, 1440, 900, theme).await;
    }
}

async fn layout_375x812(page: Arc<Page>, server: Arc<Server>) {
    for theme in ["dark", "light"] {
        check_viewport(&page, &server, 375, 812, theme).await;
    }
}

async fn layout_320x640_and_keyboard(page: Arc<Page>, server: Arc<Server>) {
    for theme in ["dark", "light"] {
        check_viewport(&page, &server, 320, 640, theme).await;
    }
    // Verify keyboard focus and outline on tab switching
    page.js(
        "document.getElementById('tab-runway').focus();",
        Value::Null,
    )
    .await;
    page.key("ArrowRight").await;
    let selected = page
        .until(
            "ArrowRight selects ledger tab with focus",
            "const el = document.getElementById('tab-ledger'); \
             return document.activeElement === el && el.getAttribute('aria-selected') === 'true';",
            Value::Null,
        )
        .await;
    assert_eq!(selected, Value::Bool(true), "keyboard tab switch works");
}

fn chosen(args: &[String]) -> impl Fn(&str) -> bool {
    let mut words = Vec::new();
    let mut skipped = Vec::new();
    let mut exact = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--skip" => skipped.extend(args.next().cloned()),
            "--exact" => exact = true,
            option if option.starts_with('-') => {}
            word => words.push(word.to_owned()),
        }
    }
    move |title: &str| {
        let holds = |word: &String| {
            if exact {
                title == word
            } else {
                title.contains(word.as_str())
            }
        };
        (words.is_empty() || words.iter().any(holds)) && !skipped.iter().any(holds)
    }
}

fn said(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|&said| said.to_owned()))
        .unwrap_or_default()
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let chosen = chosen(&args);
    let tests: Vec<&Test> = TESTS.iter().filter(|test| chosen(test.0)).collect();
    if args.iter().any(|arg| arg == "--list") {
        for (title, _) in &tests {
            println!("{title}: test");
        }
        return std::process::ExitCode::SUCCESS;
    }
    println!("\nrunning {} tests", tests.len());
    if tests.is_empty() {
        return std::process::ExitCode::SUCCESS;
    }
    let began = Instant::now();
    let server = Arc::new(Server::start().await);
    seed_fictional_data(&server).await;
    let browser = Arc::new(Browser::start().await);
    let limit = Arc::new(Semaphore::new(CONCURRENCY));

    let mut handles = Vec::with_capacity(tests.len());
    for &(title, test) in &tests {
        let server = Arc::clone(&server);
        let browser = Arc::clone(&browser);
        let limit = Arc::clone(&limit);
        handles.push(tokio::spawn(async move {
            let _permit = limit.acquire_owned().await.unwrap();
            let page = Arc::new(browser.new_page(&[]).await);
            page.open(&server.url("/healthz")).await;
            page.look("light", 1280, 720).await;
            let started = Instant::now();
            let ran = tokio::spawn(test(Arc::clone(&page), Arc::clone(&server))).await;
            let took = started.elapsed().as_secs_f64();
            page.close().await;
            (title, ran, took)
        }));
    }

    let mut failed = Vec::new();
    for handle in handles {
        let (title, ran, took) = handle.await.unwrap();
        match ran {
            Ok(()) => println!("test {title} ... ok ({took:.2}s)"),
            Err(error) => {
                println!("test {title} ... FAILED: {}", said(&*error.into_panic()));
                failed.push(title);
            }
        }
    }
    Arc::try_unwrap(browser).ok().unwrap().close().await;
    let seconds = began.elapsed().as_secs_f64();
    if failed.is_empty() {
        println!(
            "\ntest result: ok. {} passed; 0 failed; finished in {seconds:.2}s\n",
            tests.len()
        );
        std::process::ExitCode::SUCCESS
    } else {
        println!("\nfailures:");
        for title in &failed {
            println!("    {title}");
        }
        println!(
            "\ntest result: FAILED. {} passed; {} failed; finished in {seconds:.2}s\n",
            tests.len() - failed.len(),
            failed.len()
        );
        std::process::ExitCode::from(101)
    }
}
