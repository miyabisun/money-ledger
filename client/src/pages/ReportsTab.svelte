<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import { accountKindLabel, formatSignedYen, formatYen } from "../lib/format";
  import type { BsSummary, PlSummary } from "../lib/types";

  let {
    month,
    pl,
    bs,
    onMonthChange,
  }: {
    month: string;
    pl: PlSummary;
    bs: BsSummary;
    onMonthChange: (nextMonth: string) => Promise<void>;
  } = $props();

  async function handleMonthInput(event: Event) {
    const target = event.currentTarget as HTMLInputElement;
    if (/^\d{4}-\d{2}$/.test(target.value)) {
      await onMonthChange(target.value);
    }
  }
</script>

<section class="settings-section" aria-label="月次収支 PL">
  <div class="toolbar">
    <div class="month-picker">
      <label for="pl-month">対象月</label>
      <input
        id="pl-month"
        type="month"
        value={month}
        onchange={handleMonthInput}
      />
    </div>
    <div class="row-actions">
      <a class="btn" href="/api/export/csv" download>
        <Icon name="download" />
        <span>CSV</span>
      </a>
      <a class="btn btn-primary" href="/api/export/json" download>
        <Icon name="download" />
        <span>JSON エクスポート</span>
      </a>
    </div>
  </div>

  <h2>月次収支（PL・振替除外）: {pl.month}</h2>
  <div class="kpi-grid">
    <div class="kpi-card">
      <p class="kpi-label">収入合計</p>
      <p class="kpi-value">{formatYen(pl.total_income_yen)}</p>
    </div>
    <div class="kpi-card">
      <p class="kpi-label">支出合計</p>
      <p class="kpi-value">{formatYen(pl.total_expense_yen)}</p>
    </div>
    <div class="kpi-card">
      <p class="kpi-label">収支差額</p>
      <p class="kpi-value" class:danger={pl.net_yen < 0}>
        {formatSignedYen(pl.net_yen)}
      </p>
    </div>
  </div>

  {#if pl.expenses_by_category.length === 0}
    <p class="muted">この月の支出データはありません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="費目別支出テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">費目</th>
            <th scope="col" class="num">支出額</th>
          </tr>
        </thead>
        <tbody>
          {#each pl.expenses_by_category as row (row.category)}
            <tr>
              <td>{row.category}</td>
              <td class="num">{formatYen(row.amount_yen)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<section class="settings-section" aria-label="純資産 BS">
  <h2>資産・負債（BS・純資産）</h2>
  <div class="kpi-grid">
    <div class="kpi-card">
      <p class="kpi-label">純資産</p>
      <p class="kpi-value" class:danger={bs.net_worth_yen < 0}>
        {formatYen(bs.net_worth_yen)}
      </p>
    </div>
    <div class="kpi-card">
      <p class="kpi-label">銀行預金</p>
      <p class="kpi-value">{formatYen(bs.bank_cash_yen)}</p>
    </div>
    <div class="kpi-card">
      <p class="kpi-label">証券評価額</p>
      <p class="kpi-value">{formatYen(bs.securities_value_yen)}</p>
    </div>
    <div class="kpi-card">
      <p class="kpi-label">未払負債</p>
      <p class="kpi-value">{formatYen(bs.total_liabilities_yen)}</p>
    </div>
  </div>

  {#if bs.assets_by_account.length === 0}
    <p class="muted">資産口座はまだ登録されていません。</p>
  {:else}
    <div class="table-scroll" role="region" aria-label="口座別資産テーブル">
      <table>
        <thead>
          <tr>
            <th scope="col">口座名</th>
            <th scope="col">種別</th>
            <th scope="col" class="num">評価額</th>
          </tr>
        </thead>
        <tbody>
          {#each bs.assets_by_account as row (row.account_id)}
            <tr>
              <td>{row.account_name}</td>
              <td><span class="badge">{accountKindLabel(row.kind)}</span></td>
              <td class="num">{formatYen(row.value_yen)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style lang="sass">
  .month-picker
    display: inline-flex
    align-items: center
    gap: var(--sp-2)

    label
      font-size: var(--fs-sm)
      color: var(--c-muted)

    input
      min-height: 36px
      padding: var(--sp-1) var(--sp-2)
      border: 1px solid var(--c-border)
      border-radius: var(--radius-sm)
      background: var(--c-surface)
      color: var(--c-on-surface)
      font-size: var(--fs-sm)

  a.btn
    text-decoration: none
</style>
