<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { api } from "../lib/api";
  import { formatYen, todayIso } from "../lib/format";
  import type {
    Account,
    BillingRule,
    PaymentMethod,
    RunwayReport,
  } from "../lib/types";

  let {
    runway,
    accounts,
    billingRules,
    onrefresh,
  }: {
    runway: RunwayReport;
    accounts: Account[];
    billingRules: BillingRule[];
    onrefresh: () => Promise<void>;
  } = $props();

  let addBillOpen = $state(false);
  let title = $state("");
  let issuer = $state("");
  let paymentMethod = $state<PaymentMethod>("auto_debit");
  let billingRuleId = $state("");
  let withdrawalAccountId = $state("");
  let dueDate = $state(todayIso());
  let amountYen = $state("");
  let evidenceUrl = $state("");
  let submitting = $state(false);
  let formError = $state<string | null>(null);

  let bankAccounts = $derived(accounts.filter((a) => a.kind === "bank"));

  function openAddBill() {
    title = "";
    issuer = "";
    paymentMethod = "auto_debit";
    billingRuleId = "";
    withdrawalAccountId = bankAccounts[0] ? String(bankAccounts[0].id) : "";
    dueDate = todayIso();
    amountYen = "";
    evidenceUrl = "";
    formError = null;
    addBillOpen = true;
  }

  async function submitBill(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    const amount = Number.parseInt(amountYen, 10);
    if (!Number.isFinite(amount) || amount <= 0) {
      formError = "金額は正の整数で入力してください";
      return;
    }
    submitting = true;
    try {
      await api.upsertBill({
        title: title.trim(),
        issuer: issuer.trim(),
        billing_rule_id: billingRuleId ? Number(billingRuleId) : null,
        withdrawal_account_id:
          paymentMethod === "auto_debit" && withdrawalAccountId
            ? Number(withdrawalAccountId)
            : null,
        payment_method: paymentMethod,
        due_date: dueDate,
        amount_yen: amount,
        source: "manual",
        evidence_url: evidenceUrl.trim() || null,
      });
      addBillOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "登録に失敗しました";
    } finally {
      submitting = false;
    }
  }
</script>

<div class="toolbar">
  <div>
    <h2 class="section-title">引落ランウェイ・自由資金</h2>
    <p class="muted tabular-nums">
      最終残高突合: {runway.last_reconciled_at ?? "未突合"}
    </p>
  </div>
  <button class="btn btn-primary" type="button" onclick={openAddBill}>
    <Icon name="plus" />
    <span>請求予定を追加</span>
  </button>
</div>

<section class="kpi-grid" aria-label="資金サマリー">
  <div class="kpi-card">
    <p class="kpi-label">実質自由資金</p>
    <p class="kpi-value" class:danger={runway.free_cash_yen < 0}>
      {formatYen(runway.free_cash_yen)}
    </p>
    <p class="kpi-sub">銀行預金 − 未払負債</p>
  </div>
  <div class="kpi-card">
    <p class="kpi-label">銀行預金合計</p>
    <p class="kpi-value">{formatYen(runway.total_bank_cash_yen)}</p>
    <p class="kpi-sub">{runway.bank_runways.length} 口座</p>
  </div>
  <div class="kpi-card">
    <p class="kpi-label">未払負債合計</p>
    <p class="kpi-value">{formatYen(runway.total_unpaid_debt_yen)}</p>
    <p class="kpi-sub">
      確定請求 {formatYen(runway.scheduled_bills_yen)} / 未確定カード
      {formatYen(runway.unbilled_card_spend_yen)}
    </p>
  </div>
</section>

{#if runway.bank_runways.length === 0}
  <p class="state">
    銀行口座がまだ登録されていません。「口座・証券・規則」タブから銀行口座を追加してください。
  </p>
{:else}
  {#each runway.bank_runways as bank (bank.account_id)}
    <section class="panel" aria-label={bank.account_name}>
      <div class="panel-head">
        <div>
          <h3>{bank.account_name}</h3>
          <span class="muted tabular-nums">
            現在推定残高 {formatYen(bank.current_balance_yen)} · 入金期限規則:
            {bank.funding_cutoff_days_before}日前 {bank.funding_cutoff_time}
            {#if bank.retry_cutoff_time}
              / 再引落 {bank.retry_cutoff_time}
            {/if}
          </span>
        </div>
        {#if bank.has_shortfall}
          <span class="badge badge-danger tabular-nums">
            不足 {formatYen(bank.max_shortfall_yen)}
          </span>
        {:else}
          <span class="badge">不足なし</span>
        {/if}
      </div>

      {#if bank.events.length === 0}
        <p class="muted">予定されている口座振替はありません。</p>
      {:else}
        <div
          class="table-scroll"
          role="region"
          aria-label="{bank.account_name} の引落予定"
        >
          <table>
            <thead>
              <tr>
                <th scope="col">実行日</th>
                <th scope="col">入金安全期限</th>
                <th scope="col">請求名</th>
                <th scope="col" class="num">金額</th>
                <th scope="col" class="num">引落後残高</th>
                <th scope="col" class="num">過不足</th>
              </tr>
            </thead>
            <tbody>
              {#each bank.events as ev (ev.bill_id)}
                <tr>
                  <td class="tabular-nums">{ev.effective_date}</td>
                  <td class="tabular-nums">{ev.funding_deadline_at}</td>
                  <td>
                    <div>{ev.title}</div>
                    {#if ev.evidence_url}
                      <a
                        class="evidence-link"
                        href={ev.evidence_url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        <Icon name="external-link" />
                        <span>証憑</span>
                      </a>
                    {/if}
                    {#if ev.shortfall_yen > 0}
                      <details class="shortfall-detail">
                        <summary>詳細キー</summary>
                        <code class="muted">{ev.shortfall_key}</code>
                      </details>
                    {/if}
                  </td>
                  <td class="num">{formatYen(ev.amount_yen)}</td>
                  <td class="num" class:text-danger={ev.balance_after_yen < 0}>
                    {formatYen(ev.balance_after_yen)}
                  </td>
                  <td class="num">
                    {#if ev.shortfall_yen > 0}
                      <span class="badge badge-danger">
                        不足 {formatYen(ev.shortfall_yen)}
                      </span>
                    {:else}
                      <span class="muted">充足</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>
  {/each}
{/if}

{#if runway.manual_bills.length > 0}
  <section class="panel" aria-label="手動払込予定">
    <div class="panel-head">
      <h3>手動払込・口座未割当の請求</h3>
      <span class="badge">{runway.manual_bills.length} 件</span>
    </div>
    <div class="table-scroll" role="region" aria-label="手動払込一覧">
      <table>
        <thead>
          <tr>
            <th scope="col">期限日</th>
            <th scope="col">請求名</th>
            <th scope="col">発行元</th>
            <th scope="col" class="num">金額</th>
          </tr>
        </thead>
        <tbody>
          {#each runway.manual_bills as mb (mb.bill_id)}
            <tr>
              <td class="tabular-nums">{mb.effective_date}</td>
              <td>
                {mb.title}
                {#if mb.evidence_url}
                  <a
                    class="evidence-link"
                    href={mb.evidence_url}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <Icon name="external-link" />
                    <span>証憑</span>
                  </a>
                {/if}
              </td>
              <td>{mb.issuer || "—"}</td>
              <td class="num">{formatYen(mb.amount_yen)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </section>
{/if}

{#if addBillOpen}
  <Modal title="請求予定を追加" onclose={() => (addBillOpen = false)}>
    <form class="form-grid" onsubmit={submitBill}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field">
        <label for="bill-title">請求名</label>
        <input
          id="bill-title"
          type="text"
          required
          data-autofocus
          bind:value={title}
          placeholder="例: メインカード 12月請求"
        />
      </div>
      <div class="field">
        <label for="bill-issuer">発行元</label>
        <input
          id="bill-issuer"
          type="text"
          bind:value={issuer}
          placeholder="例: サンプルカード"
        />
      </div>
      <div class="field-row">
        <div class="field">
          <label for="bill-method">支払方法</label>
          <select id="bill-method" bind:value={paymentMethod}>
            <option value="auto_debit">口座振替</option>
            <option value="manual_payment">手動払込</option>
          </select>
        </div>
        <div class="field">
          <label for="bill-due">請求日 (YYYY-MM-DD)</label>
          <input id="bill-due" type="date" required bind:value={dueDate} />
        </div>
      </div>
      {#if paymentMethod === "auto_debit"}
        <div class="field-row">
          <div class="field">
            <label for="bill-bank">引落先銀行口座</label>
            <select id="bill-bank" bind:value={withdrawalAccountId}>
              <option value="">未指定</option>
              {#each bankAccounts as acc (acc.id)}
                <option value={String(acc.id)}>{acc.name}</option>
              {/each}
            </select>
          </div>
          <div class="field">
            <label for="bill-rule">引落規則（任意）</label>
            <select id="bill-rule" bind:value={billingRuleId}>
              <option value="">なし</option>
              {#each billingRules as rule (rule.id)}
                <option value={String(rule.id)}>{rule.name}</option>
              {/each}
            </select>
          </div>
        </div>
      {/if}
      <div class="field">
        <label for="bill-amount">金額（円）</label>
        <input
          id="bill-amount"
          type="number"
          min="1"
          step="1"
          required
          bind:value={amountYen}
        />
      </div>
      <div class="field">
        <label for="bill-evidence">証憑 URL（任意）</label>
        <input
          id="bill-evidence"
          type="url"
          bind:value={evidenceUrl}
          placeholder="https://shoebox.example/doc/1"
        />
      </div>
      <div class="form-actions">
        <button class="btn" type="button" onclick={() => (addBillOpen = false)}>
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
  .section-title
    margin: 0
    font-size: var(--fs-lg)
    font-weight: 600

  .shortfall-detail
    margin-top: var(--sp-1)
    font-size: var(--fs-xs)
    color: var(--c-muted)

    summary
      cursor: pointer
</style>
