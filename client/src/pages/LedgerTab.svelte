<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { api } from "../lib/api";
  import {
    billStatusLabel,
    formatYen,
    paymentMethodLabel,
    todayIso,
    txKindLabel,
    txStatusLabel,
  } from "../lib/format";
  import type {
    Account,
    Bill,
    Transaction,
    TransactionKind,
    TransactionStatus,
  } from "../lib/types";

  let {
    accounts,
    transactions,
    bills,
    onrefresh,
  }: {
    accounts: Account[];
    transactions: Transaction[];
    bills: Bill[];
    onrefresh: () => Promise<void>;
  } = $props();

  let searchQuery = $state("");
  let kindFilter = $state("");
  let statusFilter = $state("");
  let addTxOpen = $state(false);
  let actionError = $state<string | null>(null);

  let accountId = $state("");
  let peerAccountId = $state("");
  let occurredOn = $state(todayIso());
  let kind = $state<TransactionKind>("expense");
  let status = $state<TransactionStatus>("confirmed");
  let amountYen = $state("");
  let merchant = $state("");
  let category = $state("");
  let memo = $state("");
  let evidenceUrl = $state("");
  let submitting = $state(false);
  let formError = $state<string | null>(null);

  let accountNames = $derived(new Map(accounts.map((a) => [a.id, a.name])));

  let filteredTransactions = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    return transactions.filter((tx) => {
      if (kindFilter && tx.kind !== kindFilter) return false;
      if (statusFilter && tx.status !== statusFilter) return false;
      if (!q) return true;
      return (
        tx.merchant.toLowerCase().includes(q) ||
        tx.category.toLowerCase().includes(q) ||
        (tx.memo ?? "").toLowerCase().includes(q)
      );
    });
  });

  let filteredBills = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    return bills.filter((b) => {
      if (!q) return true;
      return (
        b.title.toLowerCase().includes(q) || b.issuer.toLowerCase().includes(q)
      );
    });
  });

  function openAddTx() {
    accountId = accounts[0] ? String(accounts[0].id) : "";
    peerAccountId = accounts[1] ? String(accounts[1].id) : "";
    occurredOn = todayIso();
    kind = "expense";
    status = "confirmed";
    amountYen = "";
    merchant = "";
    category = "";
    memo = "";
    evidenceUrl = "";
    formError = null;
    addTxOpen = true;
  }

  async function submitTx(event: SubmitEvent) {
    event.preventDefault();
    formError = null;
    const amount = Number.parseInt(amountYen, 10);
    if (!accountId) {
      formError = "口座を選択してください";
      return;
    }
    if (!Number.isFinite(amount) || amount <= 0) {
      formError = "金額は正の整数で入力してください";
      return;
    }
    submitting = true;
    try {
      await api.upsertTransaction({
        account_id: Number(accountId),
        occurred_on: occurredOn,
        kind,
        transfer_peer_account_id:
          kind === "transfer" && peerAccountId ? Number(peerAccountId) : null,
        amount_yen: amount,
        status,
        merchant: merchant.trim(),
        category: category.trim(),
        memo: memo.trim() || null,
        source: "manual",
        evidence_url: evidenceUrl.trim() || null,
      });
      addTxOpen = false;
      await onrefresh();
    } catch (error) {
      formError = error instanceof Error ? error.message : "登録に失敗しました";
    } finally {
      submitting = false;
    }
  }

  async function confirmTx(tx: Transaction) {
    actionError = null;
    try {
      await api.updateTransaction(tx.id, { status: "confirmed" });
      await onrefresh();
    } catch (error) {
      actionError =
        error instanceof Error ? error.message : "更新に失敗しました";
    }
  }

  async function removeTx(id: number) {
    actionError = null;
    try {
      await api.deleteTransaction(id);
      await onrefresh();
    } catch (error) {
      actionError =
        error instanceof Error ? error.message : "削除に失敗しました";
    }
  }

  async function markBillPaid(bill: Bill) {
    actionError = null;
    try {
      await api.updateBill(bill.id, { status: "paid" });
      await onrefresh();
    } catch (error) {
      actionError =
        error instanceof Error ? error.message : "更新に失敗しました";
    }
  }

  async function removeBill(id: number) {
    actionError = null;
    try {
      await api.deleteBill(id);
      await onrefresh();
    } catch (error) {
      actionError =
        error instanceof Error ? error.message : "削除に失敗しました";
    }
  }
</script>

<div class="toolbar">
  <div class="filters">
    <div class="filter-item">
      <label class="sr-only" for="ledger-search">取引・請求を検索</label>
      <input
        id="ledger-search"
        type="search"
        bind:value={searchQuery}
        placeholder="摘要・費目・請求名で検索"
      />
    </div>
    <div class="filter-item">
      <label class="sr-only" for="tx-kind-filter">種別で絞り込み</label>
      <select id="tx-kind-filter" bind:value={kindFilter}>
        <option value="">種別: すべて</option>
        <option value="expense">支出</option>
        <option value="income">収入</option>
        <option value="transfer">振替</option>
      </select>
    </div>
    <div class="filter-item">
      <label class="sr-only" for="tx-status-filter">状態で絞り込み</label>
      <select id="tx-status-filter" bind:value={statusFilter}>
        <option value="">状態: すべて</option>
        <option value="confirmed">確定</option>
        <option value="tentative">仮仕訳</option>
        <option value="needs_review">要確認</option>
      </select>
    </div>
  </div>
  <button
    class="btn btn-primary"
    type="button"
    disabled={accounts.length === 0}
    onclick={openAddTx}
  >
    <Icon name="plus" />
    <span>取引を追加</span>
  </button>
</div>

{#if actionError}
  <p class="form-error" role="alert">{actionError}</p>
{/if}

<section class="settings-section" aria-label="取引一覧">
  <h2>取引一覧（{filteredTransactions.length} 件）</h2>
  {#if filteredTransactions.length === 0}
    <p class="muted">該当する取引はありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="取引テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">日付</th>
            <th scope="col">口座</th>
            <th scope="col">摘要</th>
            <th scope="col">費目</th>
            <th scope="col">状態</th>
            <th scope="col" class="num">金額</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each filteredTransactions as tx (tx.id)}
            <tr>
              <td class="tabular-nums">{tx.occurred_on}</td>
              <td>
                {accountNames.get(tx.account_id) ?? `#${tx.account_id}`}
                {#if tx.transfer_peer_account_id}
                  → {accountNames.get(tx.transfer_peer_account_id) ??
                    `#${tx.transfer_peer_account_id}`}
                {/if}
              </td>
              <td>
                <div>{tx.merchant || "—"}</div>
                {#if tx.evidence_url}
                  <a
                    class="evidence-link"
                    href={tx.evidence_url}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <Icon name="external-link" />
                    <span>証憑</span>
                  </a>
                {/if}
              </td>
              <td>{tx.category}</td>
              <td>
                <span
                  class="badge"
                  class:badge-accent={tx.status === "tentative"}
                  class:badge-danger={tx.status === "needs_review"}
                >
                  {txKindLabel(tx.kind)} · {txStatusLabel(tx.status)}
                </span>
              </td>
              <td class="num">{formatYen(tx.amount_yen)}</td>
              <td>
                <div class="row-actions">
                  {#if tx.status !== "confirmed"}
                    <button
                      class="icon-btn"
                      type="button"
                      aria-label="{tx.merchant || '取引'} を確定する"
                      onclick={() => confirmTx(tx)}
                    >
                      <Icon name="check-check" />
                    </button>
                  {/if}
                  <button
                    class="icon-btn"
                    type="button"
                    aria-label="{tx.merchant || '取引'} を削除"
                    onclick={() => removeTx(tx.id)}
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

<section class="settings-section" aria-label="請求予定一覧">
  <h2>請求予定一覧（{filteredBills.length} 件）</h2>
  {#if filteredBills.length === 0}
    <p class="muted">該当する請求予定はありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="請求予定テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">実行日</th>
            <th scope="col">請求名</th>
            <th scope="col">方式 / 口座</th>
            <th scope="col">状態</th>
            <th scope="col" class="num">金額</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each filteredBills as bill (bill.id)}
            <tr>
              <td class="tabular-nums">
                {bill.effective_date}
                {#if bill.effective_date !== bill.due_date}
                  <div class="muted">元: {bill.due_date}</div>
                {/if}
              </td>
              <td>
                <div>{bill.title}</div>
                {#if bill.evidence_url}
                  <a
                    class="evidence-link"
                    href={bill.evidence_url}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <Icon name="external-link" />
                    <span>証憑</span>
                  </a>
                {/if}
              </td>
              <td>
                {paymentMethodLabel(bill.payment_method)}
                {#if bill.withdrawal_account_id}
                  / {accountNames.get(bill.withdrawal_account_id) ??
                    `#${bill.withdrawal_account_id}`}
                {/if}
              </td>
              <td>
                <span class="badge">{billStatusLabel(bill.status)}</span>
              </td>
              <td class="num">{formatYen(bill.amount_yen)}</td>
              <td>
                <div class="row-actions">
                  {#if bill.status === "scheduled"}
                    <button
                      class="icon-btn"
                      type="button"
                      aria-label="{bill.title} を支払済にする"
                      onclick={() => markBillPaid(bill)}
                    >
                      <Icon name="check-check" />
                    </button>
                  {/if}
                  <button
                    class="icon-btn"
                    type="button"
                    aria-label="{bill.title} を削除"
                    onclick={() => removeBill(bill.id)}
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

{#if addTxOpen}
  <Modal title="取引を追加" onclose={() => (addTxOpen = false)}>
    <form class="form-grid" onsubmit={submitTx}>
      {#if formError}
        <p class="form-error" role="alert">{formError}</p>
      {/if}
      <div class="field-row">
        <div class="field">
          <label for="tx-date">発生日</label>
          <input
            id="tx-date"
            type="date"
            required
            data-autofocus
            bind:value={occurredOn}
          />
        </div>
        <div class="field">
          <label for="tx-kind">種別</label>
          <select id="tx-kind" bind:value={kind}>
            <option value="expense">支出</option>
            <option value="income">収入</option>
            <option value="transfer">振替</option>
          </select>
        </div>
      </div>
      <div class="field-row">
        <div class="field">
          <label for="tx-account">口座</label>
          <select id="tx-account" required bind:value={accountId}>
            {#each accounts as acc (acc.id)}
              <option value={String(acc.id)}>{acc.name}</option>
            {/each}
          </select>
        </div>
        {#if kind === "transfer"}
          <div class="field">
            <label for="tx-peer">振替先口座</label>
            <select id="tx-peer" required bind:value={peerAccountId}>
              {#each accounts as acc (acc.id)}
                <option value={String(acc.id)}>{acc.name}</option>
              {/each}
            </select>
          </div>
        {:else}
          <div class="field">
            <label for="tx-status">状態</label>
            <select id="tx-status" bind:value={status}>
              <option value="confirmed">確定</option>
              <option value="tentative">仮仕訳</option>
              <option value="needs_review">要確認</option>
            </select>
          </div>
        {/if}
      </div>
      <div class="field">
        <label for="tx-amount">金額（円）</label>
        <input
          id="tx-amount"
          type="number"
          min="1"
          step="1"
          required
          bind:value={amountYen}
        />
      </div>
      <div class="field">
        <label for="tx-merchant">摘要・加盟店</label>
        <input
          id="tx-merchant"
          type="text"
          bind:value={merchant}
          placeholder="例: サンプルスーパー"
        />
      </div>
      <div class="field">
        <label for="tx-category">費目（空欄で自動分類）</label>
        <input
          id="tx-category"
          type="text"
          bind:value={category}
          placeholder="例: 食費"
        />
      </div>
      <div class="field">
        <label for="tx-memo">メモ（任意）</label>
        <input id="tx-memo" type="text" bind:value={memo} />
      </div>
      <div class="field">
        <label for="tx-evidence">証憑 URL（任意）</label>
        <input
          id="tx-evidence"
          type="url"
          bind:value={evidenceUrl}
          placeholder="https://shoebox.example/doc/1"
        />
      </div>
      <div class="form-actions">
        <button class="btn" type="button" onclick={() => (addTxOpen = false)}>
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
  .filters
    display: flex
    flex-wrap: wrap
    gap: var(--sp-2)
    flex: 1 1 240px

  .filter-item
    flex: 1 1 140px
    min-width: 0

    input, select
      width: 100%
      min-height: 36px
      padding: var(--sp-1) var(--sp-2)
      border: 1px solid var(--c-border)
      border-radius: var(--radius-sm)
      background: var(--c-surface)
      color: var(--c-on-surface)
      font-size: var(--fs-sm)

  .sr-only
    position: absolute
    width: 1px
    height: 1px
    padding: 0
    margin: -1px
    overflow: hidden
    clip: rect(0, 0, 0, 0)
    border: 0
</style>
