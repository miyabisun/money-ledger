import type {
  AccountKind,
  AssetKind,
  BillStatus,
  PaymentMethod,
  TransactionKind,
  TransactionStatus,
} from "./types";

const yenFormatter = new Intl.NumberFormat("ja-JP");

export function formatYen(amount: number): string {
  const sign = amount < 0 ? "-" : "";
  return `${sign}¥${yenFormatter.format(Math.abs(Math.trunc(amount)))}`;
}

export function formatSignedYen(amount: number): string {
  const sign = amount > 0 ? "+" : amount < 0 ? "-" : "";
  return `${sign}¥${yenFormatter.format(Math.abs(Math.trunc(amount)))}`;
}

export function currentYearMonth(now: Date = new Date()): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  return `${y}-${m}`;
}

export function todayIso(now: Date = new Date()): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function accountKindLabel(kind: AccountKind): string {
  switch (kind) {
    case "bank":
      return "銀行";
    case "credit_card":
      return "クレカ";
    case "securities":
      return "証券";
    case "cash":
      return "現金";
    case "e_money":
      return "電子マネー";
  }
}

export function txKindLabel(kind: TransactionKind): string {
  switch (kind) {
    case "expense":
      return "支出";
    case "income":
      return "収入";
    case "transfer":
      return "振替";
  }
}

export function txStatusLabel(status: TransactionStatus): string {
  switch (status) {
    case "tentative":
      return "仮仕訳";
    case "confirmed":
      return "確定";
    case "needs_review":
      return "要確認";
  }
}

export function billStatusLabel(status: BillStatus): string {
  switch (status) {
    case "scheduled":
      return "予定";
    case "paid":
      return "支払済";
    case "cancelled":
      return "取消";
  }
}

export function paymentMethodLabel(method: PaymentMethod): string {
  return method === "auto_debit" ? "口座振替" : "手動払込";
}

export function assetKindLabel(kind: AssetKind): string {
  switch (kind) {
    case "jp_stock":
      return "国内株";
    case "foreign_stock":
      return "外国株";
    case "mutual_fund":
      return "投資信託";
  }
}

export function formatDayOfMonth(day: number): string {
  return day === 31 ? "月末" : `${day}日`;
}
