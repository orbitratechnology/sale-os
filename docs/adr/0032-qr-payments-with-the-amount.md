# ADR-032: QR payments show the shop's own code with the amount in it

- **Status:** Accepted
- **Date:** 2026-12-30
- **Extends:** ADR-024 (payments through adapters)

## Context

Shops take QR payments (LankaQR in Sri Lanka) with one printed code from their bank. The customer types the
amount, and the cashier looks at a phone. Wrong amounts are the commonest mistake, and looking for the
payment afterwards is hard. Connecting a till to a bank or a card machine needs that bank's documents and
test equipment, which we do not have.

## Decision

- The owner gives the till the shop's code once, in Settings, Checkout: by camera, with a scanner that reads
  QR, or by pasting it. It is read and checked as an EMVCo merchant-presented code
  (`pos_domain::payment_qr`): its fields, its check (CRC-16), the currency. A code that already has an
  amount is for one payment and is refused.
- At payment, **the same code with the exact amount and a reference in it** is shown on the till and on the
  customer's screen. Fields that ask for a tip are left out. Who is paid stays as the bank wrote it.
- The reference is the till's code and the end of the cart's number (`R01-7F3A2C`). It is kept with the
  payment and printed on the receipt, to find the payment in the bank's statement.
- **The cashier confirms that the money arrived.** The till cannot know. The payment is recorded as any other
  that was made elsewhere: "externally confirmed by the operator" (PAY-003). The screen says to wait for the
  bank's app or message.
- The code is a business setting (`payments.qr_code`), so every till has it. It may contain the shop's own
  number at a card scheme, which looks like a card number: that one setting is not refused as card data,
  because it was read and checked as a shop's code. The audit log says that it changed, not what it is.
- Codes are drawn dark on white in the dark theme too: many bank apps read nothing else.

## Consequences

- Works offline, with any bank whose code follows the standard, and without a contract with anybody.
- Whether a bank's app takes the amount, and passes the reference on, is up to that bank. The settings have
  "Try it", and the shop has to try it before relying on it.
- A payment gateway that tells the till when the money arrived can take the cashier's place later, behind
  the terminal port of ADR-024.
