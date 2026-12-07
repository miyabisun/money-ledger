<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { api } from "../lib/api";
  import {
    accountKindLabel,
    assetKindLabel,
    formatDayOfMonth,
    formatYen,
    todayIso,
  } from "../lib/format";
  import type {
    Account,
    AccountKind,
    AssetKind,
    BillingRule,
    CategoryRule,
    Holding,
  } from "../lib/types";

  let {
    accounts,
    holdings,
    billingRules,
    categoryRules,
    onrefresh,
  }: {
    accounts: Account[];
    holdings: Holding[];
    billingRules: BillingRule[];
    categoryRules: CategoryRule[];
    onrefresh: () => Promise<void>;
  } = $props();

  let actionError = $state<string | null>(null);
  let submitting = $state(false);
  let formError = $state<string | null>(null);

  // Account modal
  let addAccountOpen = $state(false);
  let accName = $state("");
  let accKind = $state<AccountKind>("bank");
  let accInstitution = $state("");
  let accBalance = $state("0");
  let accCutoffDays = $state("1");
  let accCutoffTime = $state("23:59");
  let accRetryTime = $state("");

  // Balance anchor modal
  let balanceTarget = $state<Account | null>(null);
  let anchorBalance = $state("0");
  let anchorDate = $state(todayIso());

  // Trade modal
  let tradeOpen = $state(false);
  let tradeAccountId = $state("");
  let tradeAssetKind = $state<AssetKind>("jp_stock");
  let tradeSymbol = $state("");
  let tradeName = $state("");
  let tradeCurrency = $state("JPY");
  let tradeSide = $state<"buy" | "sell">("buy");
  let tradeQty = $state("1");
  let tradeDate = $state(todayIso());
  let tradeKey = $state("");

  // Market price modal
  let priceOpen = $state(false);
  let priceSymbol = $state("");
  let priceValue = $state("");
  let priceCurrency = $state("JPY");
  let priceFx = $state("1");
  let priceAsOf = $state(todayIso());

  // Billing rule modal
  let ruleOpen = $state(false);
  let ruleName = $state("");
  let ruleCardId = $state("");
  let ruleBankId = $state("");
  let ruleClosingDay = $state("31");
  let ruleWithdrawalDay = $state("27");
  let ruleShift = $state(true);
  let ruleCategory = $state("未分類");

  // Category rule modal
  let catRuleOpen = $state(false);
  let catPattern = $state("");
  let catCategory = $state("");
  let catPriority = $state("10");

  let bankAccounts = $derived(accounts.filter((a) => a.kind === "bank"));
  let cardAccounts = $derived(accounts.filter((a) => a.kind === "credit_card"));
  let secAccounts = $derived(accounts.filter((a) => a.kind === "securities"));
  let accountNames = $derived(new Map(accounts.map((a) => [a.id, a.name])));

  function openAddAccount() {
    accName = "";
    accKind = "bank";
    accInstitution = "";
    accBalance = "0";
    accCutoffDays = "1";
    accCutoffTime = "23:59";
    accRetryTime = "";
    formError = null;
    addAccountOpen = true;
  }

  async function submitAccount(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    submitting = true;
    try {
      await api.createAccount({
        name: accName.trim(),
        kind: accKind,
        institution: accInstitution.trim() || null,
        anchored_balance_yen: Number.parseInt(accBalance || "0", 10),
        anchored_at: todayIso(),
        funding_cutoff_days_before: Number.parseInt(accCutoffDays || "0", 10),
        funding_cutoff_time: accCutoffTime.trim() || "23:59",
        retry_cutoff_time: accRetryTime.trim() || null,
      });
      addAccountOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "登録に失敗しました";
    } finally {
      submitting = false;
    }
  }

  function openBalanceModal(account: Account) {
    balanceTarget = account;
    anchorBalance = String(account.computed_balance_yen);
    anchorDate = todayIso();
    formError = null;
  }

  async function submitBalance(event: SubmitEvent) {
    event.preventDefault();
    if (!balanceTarget) return;
    formError = null;
    submitting = true;
    try {
      await api.updateAccountBalance(balanceTarget.id, {
        anchored_balance_yen: Number.parseInt(anchorBalance, 10),
        anchored_at: anchorDate,
      });
      balanceTarget = null;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "更新に失敗しました";
    } finally {
      submitting = false;
    }
  }

  function openTradeModal() {
    tradeAccountId = secAccounts[0] ? String(secAccounts[0].id) : "";
    tradeAssetKind = "jp_stock";
    tradeSymbol = "";
    tradeName = "";
    tradeCurrency = "JPY";
    tradeSide = "buy";
    tradeQty = "1";
    tradeDate = todayIso();
    tradeKey = `manual:${Date.now()}`;
    formError = null;
    tradeOpen = true;
  }

  async function submitTrade(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    submitting = true;
    try {
      await api.applyHoldingTrade({
        account_id: Number(tradeAccountId),
        asset_kind: tradeAssetKind,
        symbol: tradeSymbol.trim(),
        name: tradeName.trim() || null,
        currency: tradeCurrency.trim().toUpperCase(),
        side: tradeSide,
        quantity: tradeQty.trim(),
        traded_on: tradeDate,
        external_key: tradeKey.trim(),
      });
      tradeOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "登録に失敗しました";
    } finally {
      submitting = false;
    }
  }

  function openPriceModal(symbol = "", currency = "JPY") {
    priceSymbol = symbol;
    priceValue = "";
    priceCurrency = currency;
    priceFx = currency === "JPY" ? "1" : "150";
    priceAsOf = todayIso();
    formError = null;
    priceOpen = true;
  }

  async function submitPrice(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    submitting = true;
    try {
      await api.upsertMarketPrice({
        symbol: priceSymbol.trim(),
        price: Number.parseFloat(priceValue),
        currency: priceCurrency.trim().toUpperCase(),
        fx_rate_jpy: Number.parseFloat(priceFx),
        as_of: priceAsOf,
      });
      priceOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "更新に失敗しました";
    } finally {
      submitting = false;
    }
  }

  function openRuleModal() {
    ruleName = "";
    ruleCardId = cardAccounts[0] ? String(cardAccounts[0].id) : "";
    ruleBankId = bankAccounts[0] ? String(bankAccounts[0].id) : "";
    ruleClosingDay = "31";
    ruleWithdrawalDay = "27";
    ruleShift = true;
    ruleCategory = "未分類";
    formError = null;
    ruleOpen = true;
  }

  async function submitRule(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    submitting = true;
    try {
      await api.createBillingRule({
        name: ruleName.trim(),
        card_account_id: ruleCardId ? Number(ruleCardId) : null,
        withdrawal_account_id: Number(ruleBankId),
        closing_day: Number.parseInt(ruleClosingDay, 10),
        withdrawal_day: Number.parseInt(ruleWithdrawalDay, 10),
        shift_to_next_business_day: ruleShift,
        default_category: ruleCategory.trim() || "未分類",
      });
      ruleOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "登録に失敗しました";
    } finally {
      submitting = false;
    }
  }

  function openCatRuleModal() {
    catPattern = "";
    catCategory = "";
    catPriority = "10";
    formError = null;
    catRuleOpen = true;
  }

  async function submitCatRule(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    submitting = true;
    try {
      await api.createCategoryRule({
        pattern: catPattern.trim(),
        category: catCategory.trim(),
        priority: Number.parseInt(catPriority || "0", 10),
      });
      catRuleOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "登録に失敗しました";
    } finally {
      submitting = false;
    }
  }

  async function runDelete(fn: () => Promise<void>) {
    actionError = null;
    try {
      await fn();
      await onrefresh();
    } catch (error) {
      actionError =
        error instanceof Error ? error.message : "削除に失敗しました";
    }
  }
</script>

{#if actionError}
  <p class="form-error" role="alert">{actionError}</p>
{/if}

<section class="settings-section" aria-label="口座一覧">
  <div class="section-head">
    <h2>口座一覧</h2>
    <button class="btn btn-primary" type="button" onclick={openAddAccount}>
      <Icon name="plus" />
      <span>口座を追加</span>
    </button>
  </div>
  {#if accounts.length === 0}
    <p class="muted">登録されている口座はありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="口座テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">口座名</th>
            <th scope="col">種別</th>
            <th scope="col">機関</th>
            <th scope="col" class="num">推定残高</th>
            <th scope="col">基準日 / 期限規則</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each accounts as acc (acc.id)}
            <tr>
              <td>{acc.name}</td>
              <td><span class="badge">{accountKindLabel(acc.kind)}</span></td>
              <td>{acc.institution ?? "—"}</td>
              <td class="num">{formatYen(acc.computed_balance_yen)}</td>
              <td class="muted tabular-nums">
                {acc.anchored_at ?? "未突合"}
                {#if acc.kind === "bank"}
                  · {acc.funding_cutoff_days_before}日前 {acc.funding_cutoff_time}
                {/if}
              </td>
              <td>
                <div class="row-actions">
                  <button
                    class="icon-btn"
                    type="button"
                    aria-label="{acc.name} の残高を補正"
                    onclick={() => openBalanceModal(acc)}
                  >
                    <Icon name="pencil" />
                  </button>
                  <button
                    class="icon-btn"
                    type="button"
                    aria-label="{acc.name} を削除"
                    onclick={() => runDelete(() => api.deleteAccount(acc.id))}
                  >
                    <Icon name="trash" />
                  </button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="settings-section" aria-label="証券保有銘柄">
  <div class="section-head">
    <h2>証券保有銘柄・公開時価</h2>
    <div class="row-actions">
      <button
        class="btn"
        type="button"
        disabled={secAccounts.length === 0}
        onclick={openTradeModal}
      >
        約定登録
      </button>
      <button class="btn" type="button" onclick={() => openPriceModal()}>
        時価更新
      </button>
    </div>
  </div>
  {#if holdings.length === 0}
    <p class="muted">保有銘柄はありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="保有銘柄テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">口座</th>
            <th scope="col">銘柄</th>
            <th scope="col">種別</th>
            <th scope="col" class="num">数量</th>
            <th scope="col" class="num">時価</th>
            <th scope="col" class="num">評価額（円）</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each holdings as h (h.id)}
            <tr>
              <td>{accountNames.get(h.account_id) ?? `#${h.account_id}`}</td>
              <td>
                <div>{h.symbol} · {h.name}</div>
                {#if h.price_as_of}
                  <div class="muted">基準日: {h.price_as_of}</div>
                {/if}
              </td>
              <td><span class="badge">{assetKindLabel(h.asset_kind)}</span></td>
              <td class="num">{h.quantity}</td>
              <td class="num">
                {h.unit_price !== null
                  ? `${h.unit_price} ${h.currency}`
                  : "未設定"}
              </td>
              <td class="num">{formatYen(h.market_value_yen)}</td>
              <td>
                <div class="row-actions">
                  <button
                    class="icon-btn"
                    type="button"
                    aria-label="{h.symbol} の時価を更新"
                    onclick={() => openPriceModal(h.symbol, h.currency)}
                  >
                    <Icon name="refresh-cw" />
                  </button>
                  <button
                    class="icon-btn"
                    type="button"
                    aria-label="{h.symbol} を削除"
                    onclick={() => runDelete(() => api.deleteHolding(h.id))}
                  >
                    <Icon name="trash" />
                  </button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="settings-section" aria-label="引落規則">
  <div class="section-head">
    <h2>引落規則</h2>
    <button
      class="btn"
      type="button"
      disabled={bankAccounts.length === 0}
      onclick={openRuleModal}
    >
      引落規則を追加
    </button>
  </div>
  {#if billingRules.length === 0}
    <p class="muted">引落規則はありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="引落規則テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">名称</th>
            <th scope="col">引落先銀行</th>
            <th scope="col">締め日 / 引落日</th>
            <th scope="col">営業日補正</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each billingRules as rule (rule.id)}
            <tr>
              <td>{rule.name}</td>
              <td>
                {accountNames.get(rule.withdrawal_account_id) ??
                  `#${rule.withdrawal_account_id}`}
              </td>
              <td class="tabular-nums">
                {formatDayOfMonth(rule.closing_day)}締 / {formatDayOfMonth(
                  rule.withdrawal_day,
                )}引落
              </td>
              <td>{rule.shift_to_next_business_day ? "翌営業日" : "固定"}</td>
              <td>
                <button
                  class="icon-btn"
                  type="button"
                  aria-label="{rule.name} を削除"
                  onclick={() =>
                    runDelete(() => api.deleteBillingRule(rule.id))}
                >
                  <Icon name="trash" />
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="settings-section" aria-label="費目自動分類ルール">
  <div class="section-head">
    <h2>費目自動分類ルール</h2>
    <button class="btn" type="button" onclick={openCatRuleModal}>
      分類ルールを追加
    </button>
  </div>
  {#if categoryRules.length === 0}
    <p class="muted">分類ルールはありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="分類ルールテーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">一致語句（摘要・メモ）</th>
            <th scope="col">費目</th>
            <th scope="col" class="num">優先度</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each categoryRules as cr (cr.id)}
            <tr>
              <td>{cr.pattern}</td>
              <td>{cr.category}</td>
              <td class="num">{cr.priority}</td>
              <td>
                <button
                  class="icon-btn"
                  type="button"
                  aria-label="{cr.pattern} のルールを削除"
                  onclick={() => runDelete(() => api.deleteCategoryRule(cr.id))}
                >
                  <Icon name="trash" />
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

{#if addAccountOpen}
  <Modal title="口座を追加" onclose={() => (addAccountOpen = false)}>
    <form class="form-grid" onsubmit={submitAccount}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field">
        <label for="acc-name">口座名</label>
        <input
          id="acc-name"
          type="text"
          required
          data-autofocus
          bind:value={accName}
          placeholder="例: メイン銀行"
        />
      </div>
      <div class="field-row">
        <div class="field">
          <label for="acc-kind">種別</label>
          <select id="acc-kind" bind:value={accKind}>
            <option value="bank">銀行</option>
            <option value="credit_card">クレカ</option>
            <option value="securities">証券</option>
            <option value="cash">現金</option>
            <option value="e_money">電子マネー</option>
          </select>
        </div>
        <div class="field">
          <label for="acc-balance">基準残高（円）</label>
          <input
            id="acc-balance"
            type="number"
            step="1"
            required
            bind:value={accBalance}
          />
        </div>
      </div>
      <div class="field">
        <label for="acc-inst">金融機関名（任意）</label>
        <input
          id="acc-inst"
          type="text"
          bind:value={accInstitution}
          placeholder="例: サンプル銀行"
        />
      </div>
      {#if accKind === "bank"}
        <div class="field-row">
          <div class="field">
            <label for="acc-cutoff-days">入金期限（何日前）</label>
            <input
              id="acc-cutoff-days"
              type="number"
              min="0"
              max="14"
              bind:value={accCutoffDays}
            />
          </div>
          <div class="field">
            <label for="acc-cutoff-time">締切時刻 (HH:MM)</label>
            <input
              id="acc-cutoff-time"
              type="text"
              bind:value={accCutoffTime}
            />
          </div>
        </div>
        <div class="field">
          <label for="acc-retry-time">当日再引落期限（任意 HH:MM）</label>
          <input
            id="acc-retry-time"
            type="text"
            bind:value={accRetryTime}
            placeholder="例: 19:00"
          />
        </div>
      {/if}
      <div class="form-actions">
        <button
          class="btn"
          type="button"
          onclick={() => (addAccountOpen = false)}
        >
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          保存
        </button>
      </div>
    </form>
  </Modal>
{/if}

{#if balanceTarget}
  <Modal
    title="残高補正: {balanceTarget.name}"
    onclose={() => (balanceTarget = null)}
  >
    <form class="form-grid" onsubmit={submitBalance}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field">
        <label for="anchor-bal">実測残高（円）</label>
        <input
          id="anchor-bal"
          type="number"
          step="1"
          required
          data-autofocus
          bind:value={anchorBalance}
        />
      </div>
      <div class="field">
        <label for="anchor-date">突合日</label>
        <input id="anchor-date" type="date" required bind:value={anchorDate} />
      </div>
      <div class="form-actions">
        <button
          class="btn"
          type="button"
          onclick={() => (balanceTarget = null)}
        >
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          更新
        </button>
      </div>
    </form>
  </Modal>
{/if}

{#if tradeOpen}
  <Modal title="約定登録（冪等差分更新）" onclose={() => (tradeOpen = false)}>
    <form class="form-grid" onsubmit={submitTrade}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field-row">
        <div class="field">
          <label for="tr-acc">証券口座</label>
          <select id="tr-acc" required bind:value={tradeAccountId}>
            {#each secAccounts as acc (acc.id)}
              <option value={String(acc.id)}>{acc.name}</option>
            {/each}
          </select>
        </div>
        <div class="field">
          <label for="tr-side">売買</label>
          <select id="tr-side" bind:value={tradeSide}>
            <option value="buy">買付</option>
            <option value="sell">売却</option>
          </select>
        </div>
      </div>
      <div class="field-row">
        <div class="field">
          <label for="tr-kind">種別</label>
          <select id="tr-kind" bind:value={tradeAssetKind}>
            <option value="jp_stock">国内株</option>
            <option value="foreign_stock">外国株</option>
            <option value="mutual_fund">投資信託</option>
          </select>
        </div>
        <div class="field">
          <label for="tr-symbol">銘柄コード</label>
          <input
            id="tr-symbol"
            type="text"
            required
            data-autofocus
            bind:value={tradeSymbol}
            placeholder="例: VTI"
          />
        </div>
      </div>
      <div class="field">
        <label for="tr-name">銘柄名</label>
        <input id="tr-name" type="text" bind:value={tradeName} />
      </div>
      <div class="field-row">
        <div class="field">
          <label for="tr-qty">数量（小数可）</label>
          <input id="tr-qty" type="text" required bind:value={tradeQty} />
        </div>
        <div class="field">
          <label for="tr-cur">通貨</label>
          <input id="tr-cur" type="text" required bind:value={tradeCurrency} />
        </div>
      </div>
      <div class="field-row">
        <div class="field">
          <label for="tr-date">約定日</label>
          <input id="tr-date" type="date" required bind:value={tradeDate} />
        </div>
        <div class="field">
          <label for="tr-key">冪等キー</label>
          <input id="tr-key" type="text" required bind:value={tradeKey} />
        </div>
      </div>
      <div class="form-actions">
        <button class="btn" type="button" onclick={() => (tradeOpen = false)}>
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          登録
        </button>
      </div>
    </form>
  </Modal>
{/if}

{#if priceOpen}
  <Modal title="公開時価を更新" onclose={() => (priceOpen = false)}>
    <form class="form-grid" onsubmit={submitPrice}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field">
        <label for="pr-symbol">銘柄コード</label>
        <input
          id="pr-symbol"
          type="text"
          required
          data-autofocus
          bind:value={priceSymbol}
        />
      </div>
      <div class="field-row">
        <div class="field">
          <label for="pr-val">単価</label>
          <input
            id="pr-val"
            type="number"
            step="any"
            min="0"
            required
            bind:value={priceValue}
          />
        </div>
        <div class="field">
          <label for="pr-cur">通貨</label>
          <input id="pr-cur" type="text" required bind:value={priceCurrency} />
        </div>
      </div>
      <div class="field-row">
        <div class="field">
          <label for="pr-fx">為替レート (JPY)</label>
          <input
            id="pr-fx"
            type="number"
            step="any"
            min="0.0001"
            required
            bind:value={priceFx}
          />
        </div>
        <div class="field">
          <label for="pr-asof">基準日</label>
          <input id="pr-asof" type="date" required bind:value={priceAsOf} />
        </div>
      </div>
      <div class="form-actions">
        <button class="btn" type="button" onclick={() => (priceOpen = false)}>
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          更新
        </button>
      </div>
    </form>
  </Modal>
{/if}

{#if ruleOpen}
  <Modal title="引落規則を追加" onclose={() => (ruleOpen = false)}>
    <form class="form-grid" onsubmit={submitRule}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field">
        <label for="rl-name">規則名</label>
        <input
          id="rl-name"
          type="text"
          required
          data-autofocus
          bind:value={ruleName}
          placeholder="例: サンプルカード 27日引落"
        />
      </div>
      <div class="field-row">
        <div class="field">
          <label for="rl-bank">引落先銀行</label>
          <select id="rl-bank" required bind:value={ruleBankId}>
            {#each bankAccounts as acc (acc.id)}
              <option value={String(acc.id)}>{acc.name}</option>
            {/each}
          </select>
        </div>
        <div class="field">
          <label for="rl-card">紐づくカード（任意）</label>
          <select id="rl-card" bind:value={ruleCardId}>
            <option value="">なし</option>
            {#each cardAccounts as acc (acc.id)}
              <option value={String(acc.id)}>{acc.name}</option>
            {/each}
          </select>
        </div>
      </div>
      <div class="field-row">
        <div class="field">
          <label for="rl-close">締め日（1〜28, 31=月末）</label>
          <input
            id="rl-close"
            type="number"
            min="1"
            max="31"
            required
            bind:value={ruleClosingDay}
          />
        </div>
        <div class="field">
          <label for="rl-wday">引落日（1〜28, 31=月末）</label>
          <input
            id="rl-wday"
            type="number"
            min="1"
            max="31"
            required
            bind:value={ruleWithdrawalDay}
          />
        </div>
      </div>
      <div class="field">
        <label for="rl-cat">既定費目</label>
        <input id="rl-cat" type="text" bind:value={ruleCategory} />
      </div>
      <label class="checkbox-field">
        <input type="checkbox" bind:checked={ruleShift} />
        <span>土日・祝日・年末年始は翌営業日に補正する</span>
      </label>
      <div class="form-actions">
        <button class="btn" type="button" onclick={() => (ruleOpen = false)}>
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          保存
        </button>
      </div>
    </form>
  </Modal>
{/if}

{#if catRuleOpen}
  <Modal title="費目自動分類ルールを追加" onclose={() => (catRuleOpen = false)}>
    <form class="form-grid" onsubmit={submitCatRule}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field">
        <label for="cr-pat">一致語句（部分一致）</label>
        <input
          id="cr-pat"
          type="text"
          required
          data-autofocus
          bind:value={catPattern}
          placeholder="例: スーパー"
        />
      </div>
      <div class="field-row">
        <div class="field">
          <label for="cr-cat">費目</label>
          <input
            id="cr-cat"
            type="text"
            required
            bind:value={catCategory}
            placeholder="例: 食費"
          />
        </div>
        <div class="field">
          <label for="cr-prio">優先度</label>
          <input id="cr-prio" type="number" step="1" bind:value={catPriority} />
        </div>
      </div>
      <div class="form-actions">
        <button class="btn" type="button" onclick={() => (catRuleOpen = false)}>
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={submitting}>
          保存
        </button>
      </div>
    </form>
  </Modal>
{/if}

<style lang="sass">
  .section-head
    display: flex
    flex-wrap: wrap
    align-items: center
    justify-content: space-between
    gap: var(--sp-2)
    margin-bottom: var(--sp-3)
    padding-bottom: var(--sp-2)
    border-bottom: 1px solid var(--c-border)

    h2
      margin: 0
      font-size: var(--fs-md)
      font-weight: 600

  .checkbox-field
    display: flex
    align-items: center
    gap: var(--sp-2)
    font-size: var(--fs-sm)
</style>
