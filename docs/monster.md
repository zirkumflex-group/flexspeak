# Monster collection

An [extra](controls-and-settings.md#extras) that tracks the Monster cans you drink. Each can you add opens a card with a random rarity.

The rules live once, in [`packages/api`](../packages/api/src/monster.rs), and the app and the [backend](../packages/backend/README.md) share them.

## Cans and cards

You pick the flavour you just drank; nothing is scanned. The backend rolls the card and stores it with the time.

| Rarity | Chance | Points |
| --- | ---: | ---: |
| Common | 60% | 100 |
| Uncommon | 25% | 250 |
| Rare | 10% | 500 |
| Mythic | 4% | 1,000 |
| Legendary | 1% | 2,500 |

- The roll is an HMAC of the flavour, the server's time and the can's number, with a secret key per account that never leaves the server. Nobody can predict or choose a card.
- Rarity is stored with the can and never recomputed.
- A removed can no longer counts. Its number isn't reused, so removing and adding again is an ordinary new roll.
- An account can add ten cans a minute. There is no daily limit, and nothing depends on how much somebody drinks.

## Leaderboard

- Three rankings: points this month, points of all months together, and collection (different cards: each flavour at each rarity).
- Each month starts at zero. Days and months follow Central European time for everybody.
- Every can counts, repeats too. Ties share a place.
- Selecting a person opens their board, read-only.

## Privacy

Others can see what you drank and when. **Share what you track** is on by default; switching it off removes you from the leaderboard at once and hides your board, cards and caffeine.

Linking a TeamSpeak identity sends its public key and a signature. Private keys never leave the computer.

## Left out on purpose

- Trading, gifting or selling cards
- Odds or cards that depend on how much somebody drinks
- Monster's own artwork
