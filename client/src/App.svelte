<script lang="ts">
  import { onMount } from "svelte";
  import Header from "./lib/Header.svelte";
  import { api } from "./lib/api";
  import { currentYearMonth } from "./lib/format";
  import type {
    Account,
    AccountMapping,
    Bill,
    BillingRule,
    BsSummary,
    CategoryRule,
    Holding,
    PlSummary,
    ReviewItem,
    RunwayReport,
    Transaction,
  } from "./lib/types";
  import ImportTab from "./pages/ImportTab.svelte";
  import LedgerTab from "./pages/LedgerTab.svelte";
  import ManageTab from "./pages/ManageTab.svelte";
  import ReportsTab from "./pages/ReportsTab.svelte";
  import RunwayTab from "./pages/RunwayTab.svelte";

  type TabId = "runway" | "ledger" | "import" | "manage" | "reports";

  const TABS: { id: TabId; label: string }[] = [
    { id: "runway", label: "資金繰り" },
    { id: "ledger", label: "取引・請求" },
    { id: "import", label: "取込・突合" },
    { id: "manage", label: "口座・証券・規則" },
    { id: "reports", label: "収支・資産" },
  ];

  let activeTab = $state<TabId>("runway");
  let tabButtons = $state<(HTMLButtonElement | undefined)[]>([]);
  let month = $state(currentYearMonth());

  let loadState = $state<"loading" | "ready" | "error">("loading");
  let errorMessage = $state<string | null>(null);

  let runway = $state<RunwayReport | null>(null);
  let accounts = $state<Account[]>([]);
  let billingRules = $state<BillingRule[]>([]);
  let bills = $state<Bill[]>([]);
  let transactions = $state<Transaction[]>([]);
  let categoryRules = $state<CategoryRule[]>([]);
  let holdings = $state<Holding[]>([]);
  let accountMappings = $state<AccountMapping[]>([]);
  let reviewItems = $state<ReviewItem[]>([]);
  let pl = $state<PlSummary | null>(null);
  let bs = $state<BsSummary | null>(null);

  async function loadAll() {
    loadState = runway ? "ready" : "loading";
    errorMessage = null;
    try {
      const [r, accs, brs, bsList, txs, crs, hlds, maps, revs, plData, bsData] =
        await Promise.all([
          api.getRunway(),
          api.getAccounts(),
          api.getBillingRules(),
          api.getBills(),
          api.getTransactions(),
          api.getCategoryRules(),
          api.getHoldings(),
          api.getAccountMappings(),
          api.getReviewItems(),
          api.getPl(month),
          api.getBs(),
        ]);
      runway = r;
      accounts = accs;
      billingRules = brs;
      bills = bsList;
      transactions = txs;
      categoryRules = crs;
      holdings = hlds;
      accountMappings = maps;
      reviewItems = revs;
      pl = plData;
      bs = bsData;
      loadState = "ready";
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "読み込みに失敗しました";
      loadState = "error";
    }
  }

  async function handleMonthChange(nextMonth: string) {
    month = nextMonth;
    try {
      pl = await api.getPl(month);
    } catch (error) {
      errorMessage =
        error instanceof Error ? error.message : "収支の取得に失敗しました";
    }
  }

  function onTabKeydown(event: KeyboardEvent, index: number) {
    let next: number | undefined;
    if (event.key === "ArrowRight") {
      next = (index + 1) % TABS.length;
    } else if (event.key === "ArrowLeft") {
      next = (index - 1 + TABS.length) % TABS.length;
    } else if (event.key === "Home") {
      next = 0;
    } else if (event.key === "End") {
      next = TABS.length - 1;
    }
    if (next === undefined) return;
    event.preventDefault();
    activeTab = TABS[next].id;
    tabButtons[next]?.focus();
  }

  onMount(() => {
    void loadAll();
  });
</script>

<Header />

<main class="content content-wide" data-state={loadState}>
  <div class="tabs" role="tablist" aria-label="表示切替">
    {#each TABS as tab, index (tab.id)}
      <button
        id="tab-{tab.id}"
        class="tab"
        type="button"
        role="tab"
        aria-selected={activeTab === tab.id}
        aria-controls="panel-{tab.id}"
        tabindex={activeTab === tab.id ? 0 : -1}
        bind:this={tabButtons[index]}
        onclick={() => (activeTab = tab.id)}
        onkeydown={(event) => onTabKeydown(event, index)}
      >
        {tab.label}
      </button>
    {/each}
  </div>

  <div
    id="panel-{activeTab}"
    class="tab-panel"
    role="tabpanel"
    aria-labelledby="tab-{activeTab}"
  >
    {#if loadState === "loading"}
      <p class="state" role="status">
        <span class="spinner" aria-hidden="true"></span>読み込み中…
      </p>
    {:else if loadState === "error"}
      <div class="state-wrap">
        <p class="state error" role="alert">
          {errorMessage ?? "データの取得に失敗しました"}
        </p>
        <button class="btn" type="button" onclick={loadAll}>再読み込み</button>
      </div>
    {:else if runway && pl && bs}
      {#if activeTab === "runway"}
        <RunwayTab {runway} {accounts} {billingRules} onrefresh={loadAll} />
      {:else if activeTab === "ledger"}
        <LedgerTab {accounts} {transactions} {bills} onrefresh={loadAll} />
      {:else if activeTab === "import"}
        <ImportTab
          {accounts}
          {accountMappings}
          {reviewItems}
          onrefresh={loadAll}
        />
      {:else if activeTab === "manage"}
        <ManageTab
          {accounts}
          {holdings}
          {billingRules}
          {categoryRules}
          onrefresh={loadAll}
        />
      {:else if activeTab === "reports"}
        <ReportsTab {month} {pl} {bs} onMonthChange={handleMonthChange} />
      {/if}
    {/if}
  </div>
</main>

<style lang="sass">
  .tab-panel
    padding-top: var(--sp-4)
</style>
