<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { api } from "../lib/api";
  import { formatYen } from "../lib/format";
  import type {
    Account,
    AccountMapping,
    ImportProvider,
    ImportReport,
    ReviewItem,
  } from "../lib/types";

  let {
    accounts,
    accountMappings,
    reviewItems,
    onrefresh,
  }: {
    accounts: Account[];
    accountMappings: AccountMapping[];
    reviewItems: ReviewItem[];
    onrefresh: () => Promise<void>;
  } = $props();

  let provider = $state<ImportProvider>("moneytree");
  let selectedFile = $state<File | null>(null);
  let busy = $state(false);
  let errorMessage = $state<string | null>(null);
  let statusMessage = $state<string | null>(null);
  let report = $state<ImportReport | null>(null);

  // Inline mapping selections for unmapped accounts in preview
  let unmappedSelection = $state<Record<string, string>>({});

  // Manual mapping modal
  let addMappingOpen = $state(false);
  let mapProvider = $state<ImportProvider>("moneytree");
  let mapExtKey = $state("");
  let mapAccountId = $state("");
  let mapError = $state<string | null>(null);

  let accountNames = $derived(new Map(accounts.map((a) => [a.id, a.name])));

  let canCommit = $derived(
    report !== null &&
      report.dry_run &&
      report.provider === provider &&
      report.unmapped_accounts.length === 0 &&
      selectedFile !== null,
  );

  function providerLabel(p: ImportProvider): string {
    return p === "moneytree" ? "Moneytree" : "MoneyForward";
  }

  function outcomeLabel(outcome: string): string {
    switch (outcome) {
      case "imported":
        return "新規取込";
      case "deduplicated":
        return "重複スキップ";
      case "reconciled_tentative":
        return "仮仕訳確定";
      case "needs_review":
        return "要確認";
      case "settled_bill":
        return "請求消込";
      case "transfer":
        return "口座間振替";
      default:
        return outcome;
    }
  }

  function handleFileChange(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    selectedFile = input.files?.[0] ?? null;
    report = null;
    errorMessage = null;
    statusMessage = null;
  }

  function handleProviderChange() {
    report = null;
    errorMessage = null;
    statusMessage = null;
  }

  async function runPreview() {
    if (!selectedFile) {
      errorMessage = "取り込むファイルを選択してください";
      return;
    }
    busy = true;
    errorMessage = null;
    statusMessage = null;
    try {
      const res = await api.importStatement(provider, selectedFile, true);
      report = res;
      const defaults: Record<string, string> = {};
      const fallbackId = accounts[0] ? String(accounts[0].id) : "";
      for (const u of res.unmapped_accounts) {
        defaults[u.external_account_key] =
          unmappedSelection[u.external_account_key] || fallbackId;
      }
      unmappedSelection = defaults;
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "プレビューに失敗しました";
    } finally {
      busy = false;
    }
  }

  async function runCommit() {
    if (!selectedFile) return;
    busy = true;
    errorMessage = null;
    statusMessage = null;
    try {
      const res = await api.importStatement(provider, selectedFile, false);
      report = res;
      statusMessage = `取り込み完了: 新規 ${res.imported} 件・仮仕訳確定 ${res.reconciled_tentative} 件・要確認 ${res.needs_review} 件・請求消込 ${res.settled_bills} 件・重複スキップ ${res.deduplicated} 件`;
      await onrefresh();
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "取り込みに失敗しました";
    } finally {
      busy = false;
    }
  }

  async function saveInlineMapping(externalKey: string) {
    const accIdStr = unmappedSelection[externalKey];
    if (!accIdStr) {
      errorMessage = "紐付け先の口座を選択してください";
      return;
    }
    busy = true;
    errorMessage = null;
    try {
      await api.upsertAccountMapping({
        provider,
        external_account_key: externalKey,
        account_id: Number(accIdStr),
      });
      await onrefresh();
      if (selectedFile) {
        await runPreview();
      }
    } catch (error) {
      errorMessage =
        error instanceof Error
          ? error.message
          : "マッピングの保存に失敗しました";
    } finally {
      busy = false;
    }
  }

  async function resolveMerge(reviewTxId: number, targetTxId: number) {
    busy = true;
    errorMessage = null;
    statusMessage = null;
    try {
      await api.resolveReview(reviewTxId, {
        action: "merge",
        target_transaction_id: targetTxId,
      });
      statusMessage = "仮仕訳と統合して確定しました";
      await onrefresh();
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "統合に失敗しました";
    } finally {
      busy = false;
    }
  }

  async function resolveSeparate(reviewTxId: number) {
    busy = true;
    errorMessage = null;
    statusMessage = null;
    try {
      await api.resolveReview(reviewTxId, { action: "confirm_separate" });
      statusMessage = "別取引として確定しました";
      await onrefresh();
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "確定に失敗しました";
    } finally {
      busy = false;
    }
  }

  function openAddMapping() {
    mapProvider = provider;
    mapExtKey = "";
    mapAccountId = accounts[0] ? String(accounts[0].id) : "";
    mapError = null;
    addMappingOpen = true;
  }

  async function submitMapping(event: SubmitEvent) {
    event.preventDefault();
    mapError = null;
    if (!mapExtKey.trim() || !mapAccountId) {
      mapError = "外部口座名と紐付け先口座を入力してください";
      return;
    }
    busy = true;
    try {
      await api.upsertAccountMapping({
        provider: mapProvider,
        external_account_key: mapExtKey.trim(),
        account_id: Number(mapAccountId),
      });
      addMappingOpen = false;
      await onrefresh();
    } catch (error) {
      mapError = error instanceof Error ? error.message : "保存に失敗しました";
    } finally {
      busy = false;
    }
  }

  async function removeMapping(id: number) {
    busy = true;
    errorMessage = null;
    try {
      await api.deleteAccountMapping(id);
      await onrefresh();
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "削除に失敗しました";
    } finally {
      busy = false;
    }
  }
</script>

{#if errorMessage}
  <p class="form-error" role="alert">{errorMessage}</p>
{/if}

{#if statusMessage}
  <p class="status-banner" role="status">{statusMessage}</p>
{/if}

<section class="settings-section" aria-label="明細ファイルの取り込み">
  <h2>明細ファイルの取り込み</h2>
  <div class="panel">
    <div class="form-grid">
      <div class="import-fields">
        <div class="field">
          <label for="import-provider">取り込み形式</label>
          <select
            id="import-provider"
            bind:value={provider}
            onchange={handleProviderChange}
            disabled={busy}
          >
            <option value="moneytree">Moneytree（CSV / XLSX）</option>
            <option value="moneyforward"
              >MoneyForward 過去履歴（10 列 CSV）</option
            >
          </select>
        </div>
        <div class="field">
          <label for="import-file">明細ファイル</label>
          <input
            id="import-file"
            type="file"
            accept={provider === "moneytree" ? ".csv,.xlsx" : ".csv"}
            onchange={handleFileChange}
            disabled={busy}
          />
        </div>
      </div>

      <div class="form-actions">
        {#if canCommit}
          <button
            class="btn"
            type="button"
            disabled={busy || !selectedFile}
            onclick={runPreview}
          >
            再プレビュー
          </button>
          <button
            class="btn btn-primary"
            type="button"
            disabled={busy}
            onclick={runCommit}
          >
            {busy ? "取り込み中…" : "本取り込みを実行"}
          </button>
        {:else}
          <button
            class="btn btn-primary"
            type="button"
            disabled={busy || !selectedFile}
            onclick={runPreview}
          >
            {busy ? "解析中…" : "プレビューを実行"}
          </button>
        {/if}
      </div>
    </div>
  </div>

  {#if report}
    <div class="kpi-grid" aria-label="取り込み結果サマリー">
      <div class="kpi-card">
        <p class="kpi-label">新規取込</p>
        <p class="kpi-value">{report.imported} 件</p>
      </div>
      <div class="kpi-card">
        <p class="kpi-label">仮仕訳確定</p>
        <p class="kpi-value">{report.reconciled_tentative} 件</p>
      </div>
      <div class="kpi-card">
        <p class="kpi-label">要確認</p>
        <p class="kpi-value" class:danger={report.needs_review > 0}>
          {report.needs_review} 件
        </p>
      </div>
      <div class="kpi-card">
        <p class="kpi-label">請求消込</p>
        <p class="kpi-value">{report.settled_bills} 件</p>
      </div>
      <div class="kpi-card">
        <p class="kpi-label">重複スキップ</p>
        <p class="kpi-value">{report.deduplicated} 件</p>
      </div>
    </div>

    {#if report.unmapped_accounts.length > 0}
      <div class="panel">
        <div class="panel-head">
          <h3>未登録の口座名（マッピング設定が必要）</h3>
          <span class="badge badge-danger">
            {report.unmapped_accounts.length} 件未紐付け
          </span>
        </div>
        <div class="table-scroll" role="region" aria-label="未登録口座テーブル">
          <table>
            <thead>
              <tr>
                <th scope="col">外部口座名</th>
                <th scope="col" class="num">件数</th>
                <th scope="col">紐付け先口座</th>
                <th scope="col">操作</th>
              </tr>
            </thead>
            <tbody>
              {#each report.unmapped_accounts as u (u.external_account_key)}
                <tr>
                  <td>
                    <div>{u.external_account_key}</div>
                    {#if u.sample_merchant}
                      <div class="muted">例: {u.sample_merchant}</div>
                    {/if}
                  </td>
                  <td class="num">{u.row_count}</td>
                  <td>
                    <label
                      class="sr-only"
                      for="map-select-{u.external_account_key}"
                    >
                      {u.external_account_key} の紐付け先口座
                    </label>
                    <select
                      id="map-select-{u.external_account_key}"
                      class="inline-select"
                      bind:value={unmappedSelection[u.external_account_key]}
                      disabled={accounts.length === 0 || busy}
                    >
                      {#each accounts as acc (acc.id)}
                        <option value={String(acc.id)}>{acc.name}</option>
                      {/each}
                    </select>
                  </td>
                  <td>
                    <button
                      class="btn"
                      type="button"
                      disabled={accounts.length === 0 || busy}
                      onclick={() => saveInlineMapping(u.external_account_key)}
                    >
                      保存して再確認
                    </button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}

    {#if report.account_balances.length > 0}
      <div class="panel">
        <div class="panel-head">
          <h3>銀行残高の整合確認</h3>
        </div>
        <div class="table-scroll" role="region" aria-label="残高整合テーブル">
          <table>
            <thead>
              <tr>
                <th scope="col">口座</th>
                <th scope="col" class="num">基準残高</th>
                <th scope="col" class="num">今回増減</th>
                <th scope="col" class="num">整合後残高</th>
              </tr>
            </thead>
            <tbody>
              {#each report.account_balances as bal (bal.account_id)}
                <tr>
                  <td>
                    <div>{bal.account_name}</div>
                    <div class="muted tabular-nums">
                      基準日: {bal.anchored_at ?? "未設定"}
                    </div>
                  </td>
                  <td class="num">{formatYen(bal.anchored_balance_yen)}</td>
                  <td class="num">{formatYen(bal.delta_yen)}</td>
                  <td class="num">{formatYen(bal.computed_balance_yen)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}

    {#if report.preview_rows.length > 0}
      <details class="panel" open={report.dry_run}>
        <summary class="details-summary">
          明細プレビュー（{report.preview_rows.length} 行）
        </summary>
        <div
          class="table-scroll"
          role="region"
          aria-label="明細プレビューテーブル"
        >
          <table>
            <thead>
              <tr>
                <th scope="col">日付</th>
                <th scope="col">口座</th>
                <th scope="col">摘要</th>
                <th scope="col">判定</th>
                <th scope="col" class="num">金額</th>
              </tr>
            </thead>
            <tbody>
              {#each report.preview_rows as row (`${row.row_number}-${row.outcome}`)}
                <tr>
                  <td class="tabular-nums">{row.occurred_on}</td>
                  <td>{row.account_name}</td>
                  <td>
                    <div>{row.description || "—"}</div>
                    {#if row.note}
                      <div class="muted">{row.note}</div>
                    {/if}
                  </td>
                  <td>
                    <span
                      class="badge"
                      class:badge-accent={row.outcome ===
                        "reconciled_tentative" ||
                        row.outcome === "settled_bill"}
                      class:badge-danger={row.outcome === "needs_review"}
                    >
                      {outcomeLabel(row.outcome)}
                    </span>
                  </td>
                  <td class="num">{formatYen(row.signed_amount_yen)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </details>
    {/if}
  {/if}
</section>

<section class="settings-section" aria-label="要確認の突合候補">
  <h2>要確認の突合候補（{reviewItems.length} 件）</h2>
  {#if reviewItems.length === 0}
    <p class="muted">要確認の取引はありません。</p>
  {:else}
    {#each reviewItems as item (item.transaction.id)}
      <div class="panel">
        <div class="panel-head">
          <div>
            <h3>
              {item.transaction.merchant || "（摘要なし）"} ·
              <span class="tabular-nums"
                >{formatYen(item.transaction.amount_yen)}</span
              >
            </h3>
            <p class="muted tabular-nums">
              {item.transaction.occurred_on} ·
              {accountNames.get(item.transaction.account_id) ??
                `#${item.transaction.account_id}`}
              · {item.transaction.category}
            </p>
          </div>
          <button
            class="btn"
            type="button"
            disabled={busy}
            onclick={() => resolveSeparate(item.transaction.id)}
          >
            別取引として確定
          </button>
        </div>

        {#if item.candidates.length === 0}
          <p class="muted">紐づく仮仕訳候補はありません。</p>
        {:else}
          <ul class="divider-list">
            {#each item.candidates as cand (cand.candidate_transaction_id)}
              <li class="candidate-row">
                <div class="candidate-info">
                  <div>
                    <strong>{cand.candidate.merchant || "（仮仕訳）"}</strong>
                    <span class="tabular-nums">
                      {formatYen(cand.candidate.amount_yen)}
                    </span>
                  </div>
                  <div class="muted tabular-nums">
                    {cand.candidate.occurred_on} · 差額 {formatYen(
                      cand.amount_diff_yen,
                    )} · 日付差 {cand.date_diff_days} 日
                  </div>
                </div>
                <button
                  class="btn"
                  type="button"
                  disabled={busy}
                  onclick={() =>
                    resolveMerge(
                      item.transaction.id,
                      cand.candidate_transaction_id,
                    )}
                >
                  この仮仕訳と統合
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/each}
  {/if}
</section>

<section class="settings-section" aria-label="口座名マッピング一覧">
  <div class="section-head">
    <h2>口座名マッピング（{accountMappings.length} 件）</h2>
    <button
      class="btn"
      type="button"
      disabled={accounts.length === 0}
      onclick={openAddMapping}
    >
      マッピングを追加
    </button>
  </div>
  {#if accountMappings.length === 0}
    <p class="muted">保存された口座名マッピングはありません。</p>
  {:else}
    <div
      class="table-scroll"
      role="region"
      aria-label="口座名マッピングテーブル"
    >
      <table>
        <thead>
          <tr>
            <th scope="col">形式</th>
            <th scope="col">外部口座名</th>
            <th scope="col">紐付け先口座</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {#each accountMappings as m (m.id)}
            <tr>
              <td><span class="badge">{providerLabel(m.provider)}</span></td>
              <td>{m.external_account_key}</td>
              <td>{accountNames.get(m.account_id) ?? `#${m.account_id}`}</td>
              <td>
                <button
                  class="icon-btn"
                  type="button"
                  aria-label="{m.external_account_key} のマッピングを削除"
                  disabled={busy}
                  onclick={() => removeMapping(m.id)}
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

{#if addMappingOpen}
  <Modal
    title="口座名マッピングを追加"
    onclose={() => (addMappingOpen = false)}
  >
    <form class="form-grid" onsubmit={submitMapping}>
      {#if mapError}
        <p class="form-error" role="alert">{mapError}</p>
      {/if}
      <div class="field">
        <label for="map-provider">取り込み形式</label>
        <select id="map-provider" bind:value={mapProvider}>
          <option value="moneytree">Moneytree</option>
          <option value="moneyforward">MoneyForward</option>
        </select>
      </div>
      <div class="field">
        <label for="map-ext-key">外部口座名（CSV/XLSX の口座名）</label>
        <input
          id="map-ext-key"
          type="text"
          required
          data-autofocus
          bind:value={mapExtKey}
          placeholder="例: サンプル銀行 / 普通口座"
        />
      </div>
      <div class="field">
        <label for="map-account">台帳の口座</label>
        <select id="map-account" required bind:value={mapAccountId}>
          {#each accounts as acc (acc.id)}
            <option value={String(acc.id)}>{acc.name}</option>
          {/each}
        </select>
      </div>
      <div class="form-actions">
        <button
          class="btn"
          type="button"
          onclick={() => (addMappingOpen = false)}
        >
          キャンセル
        </button>
        <button class="btn btn-primary" type="submit" disabled={busy}>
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

  .import-fields
    display: grid
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr))
    gap: var(--sp-3)

  .status-banner
    margin: 0 0 var(--sp-3)
    padding: var(--sp-2) var(--sp-3)
    border: 1px solid var(--c-accent)
    border-radius: var(--radius-sm)
    background: var(--c-accent-subtle)
    color: var(--c-on-surface)
    font-size: var(--fs-sm)

  .inline-select
    width: 100%
    min-width: 120px
    min-height: 36px
    padding: var(--sp-1) var(--sp-2)
    border: 1px solid var(--c-border)
    border-radius: var(--radius-sm)
    background: var(--c-surface)
    color: var(--c-on-surface)
    font-size: var(--fs-sm)

  .details-summary
    cursor: pointer
    font-size: var(--fs-sm)
    font-weight: 600
    padding: var(--sp-1) 0

  .candidate-row
    display: flex
    flex-wrap: wrap
    align-items: center
    justify-content: space-between
    gap: var(--sp-2)

  .candidate-info
    min-width: 0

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
