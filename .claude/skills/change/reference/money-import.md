# Statement mapping

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Money's CSV column mapping, from blocks

No new canvas. The import is a pushed page of blocks over the remembered layout (the `layout` of `account.remember_layout`: `delimiter`, `date_order`, `sign_mode`, `date_col`, `amount_col`, `debit_col`, `credit_col`, `indicator_col`, `indicator_out_value`, `desc_col`, `memo_col`):

| Block | Meaning |
| --- | --- |
| `choice` (menu) per column role | Which CSV column holds Date, Description, Amount (or Debit and Credit, or Amount and an indicator), Memo; options are the file's headers |
| `choice` (segmented) | `date_order` (month first, day first, year first) and `sign_mode` (signed, debit and credit, indicator, flip) |
| `section` of three `row`s | A three-row preview of the lines this mapping makes, with the sign and date as parsed |
| `empty` / `facts` | A sentence when the mapping cannot make a line ("This layout does not say which columns hold the amount") |
| `form.explicit` | Cancel and Import |

Import runs `txn.add` with qualifier `csv` over the lines in one commit (`arrived_via='csv'`; lines are hand lines the member can edit) and saves the layout with `account.remember_layout` in the same commit.
