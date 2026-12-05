import { centsToInput } from '../career/money';
import { expensesApi, licencesApi, positionsApi } from './budget-api';
import type {
  Expense,
  ExpenseFields,
  Licence,
  LicenceFields,
  Line,
  Position,
  PositionFields,
  RowsApi,
} from './budget-api';

/** How a form field is typed in; its label is `budget.<kind>.field.<name>`. */
export interface Field {
  name: string;
  type: 'text' | 'money' | 'month' | 'date' | 'seats' | 'choice';
  optional?: boolean;
  maxLength?: number;
  /** For `choice`: the values, labelled `budget.<kind>.<name>.<value>`. */
  choices?: readonly string[];
  /** Suggest the overview's earlier expense categories. */
  suggest?: boolean;
}

export type Values = Readonly<Record<string, string>>;

/** How the list shows a cell: as typed, money, a day, a month, or a choice's label. */
export type Cell =
  | { text: string }
  | { money: number }
  | { day: string | null }
  | { month: string }
  | { choice: string };

/** One kind of budget row: its API, its form fields and its list columns. */
export interface RowKind<Row extends { id: string }, Fields> {
  /** The i18n prefix, `budget.<key>`. */
  key: 'positions' | 'licences' | 'expenses';
  line: Line;
  api: RowsApi<Row, Fields>;
  fields: readonly Field[];
  /** The column labels, `budget.<key>.column.<name>`, and each row's cells. */
  columns: readonly string[];
  cells: (row: Row) => readonly Cell[];
  name: (row: Row) => string;
  /** The form's starting values: the row's, or a new row's for `year`. */
  values: (row: Row | null, year: number, today: string) => Values;
  /** The body from the checked form: `value` reads a field, `cents` a money field. */
  body: (value: (name: string) => string, cents: (name: string) => number, year: number) => Fields;
}

const POSITION_STATES = ['open', 'filled', 'cancelled'] as const;
const BILLINGS = ['monthly', 'yearly'] as const;

export const positionsKind: RowKind<Position, PositionFields> = {
  key: 'positions',
  line: 'headcount',
  api: positionsApi,
  fields: [
    { name: 'title', type: 'text', maxLength: 200 },
    { name: 'startsOn', type: 'month' },
    { name: 'yearlyCostCents', type: 'money' },
    { name: 'state', type: 'choice', choices: POSITION_STATES },
  ],
  columns: ['title', 'startsOn', 'yearlyCostCents', 'state'],
  cells: (row) => [
    { text: row.title },
    { month: row.startsOn },
    { money: row.yearlyCostCents },
    { choice: row.state },
  ],
  name: (row) => row.title,
  values: (row, year) => ({
    title: row?.title ?? '',
    startsOn: row?.startsOn ?? `${year}-01`,
    yearlyCostCents: centsToInput(row?.yearlyCostCents ?? null),
    state: row?.state ?? 'open',
  }),
  body: (value, cents) => ({
    title: value('title'),
    startsOn: value('startsOn'),
    yearlyCostCents: cents('yearlyCostCents'),
    state: value('state'),
  }),
};

export const licencesKind: RowKind<Licence, LicenceFields> = {
  key: 'licences',
  line: 'licences',
  api: licencesApi,
  fields: [
    { name: 'name', type: 'text', maxLength: 200 },
    { name: 'vendor', type: 'text', maxLength: 200, optional: true },
    { name: 'seats', type: 'seats' },
    { name: 'unitCostCents', type: 'money' },
    { name: 'billing', type: 'choice', choices: BILLINGS },
    { name: 'renewsOn', type: 'date', optional: true },
  ],
  columns: ['name', 'vendor', 'seats', 'unitCostCents', 'billing', 'renewsOn', 'yearlyCostCents'],
  cells: (row) => [
    { text: row.name },
    { text: row.vendor },
    { text: String(row.seats) },
    { money: row.unitCostCents },
    { choice: row.billing },
    { day: row.renewsOn ?? null },
    { money: row.yearlyCostCents },
  ],
  name: (row) => row.name,
  values: (row) => ({
    name: row?.name ?? '',
    vendor: row?.vendor ?? '',
    seats: row === null ? '' : String(row.seats),
    unitCostCents: centsToInput(row?.unitCostCents ?? null),
    billing: row?.billing ?? 'monthly',
    renewsOn: row?.renewsOn ?? '',
  }),
  body: (value, cents, year) => ({
    year,
    name: value('name'),
    vendor: value('vendor'),
    seats: Number(value('seats')),
    unitCostCents: cents('unitCostCents'),
    billing: value('billing'),
    renewsOn: value('renewsOn') === '' ? null : value('renewsOn'),
  }),
};

export const expensesKind: RowKind<Expense, ExpenseFields> = {
  key: 'expenses',
  line: 'expenses',
  api: expensesApi,
  fields: [
    { name: 'spentOn', type: 'date' },
    { name: 'label', type: 'text', maxLength: 200 },
    { name: 'category', type: 'text', maxLength: 60, optional: true, suggest: true },
    { name: 'amountCents', type: 'money' },
  ],
  columns: ['spentOn', 'label', 'category', 'amountCents'],
  cells: (row) => [
    { day: row.spentOn },
    { text: row.label },
    { text: row.category },
    { money: row.amountCents },
  ],
  name: (row) => row.label,
  // A new expense defaults to today in the current year, else to the year's first day.
  values: (row, year, today) => ({
    spentOn: row?.spentOn ?? (today.startsWith(`${year}-`) ? today : `${year}-01-01`),
    label: row?.label ?? '',
    category: row?.category ?? '',
    amountCents: centsToInput(row?.amountCents ?? null),
  }),
  body: (value, cents) => ({
    spentOn: value('spentOn'),
    label: value('label'),
    category: value('category'),
    amountCents: cents('amountCents'),
  }),
};
