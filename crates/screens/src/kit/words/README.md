# The words a generated password is made of

`english.txt` holds 8,144 lowercase English words of three to ten letters, one to a line, sorted and without a repeat. `kit/password.rs` draws from it. Its tests check the count, the spelling and that no removed word is back.

| Source | Taken | Licence |
| --- | --- | --- |
| [EFF large word list](https://www.eff.org/files/2016/07/18/eff_large_wordlist.txt) (SHA-256 `addd3553…903e`) | 7,332 of 7,776 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), © Electronic Frontier Foundation, [copyright policy](https://www.eff.org/copyright) |
| [EFF short word list 1](https://www.eff.org/files/2016/09/08/eff_short_wordlist_1.txt) (SHA-256 `8f5ca830…ae69`) | 153 not in the large list | as above |
| [EFF short word list 2](https://www.eff.org/files/2016/09/08/eff_short_wordlist_2_0.txt) (SHA-256 `22b45c52…25e4`) | 203 in neither | as above |
| The English words of the [`bip39` crate](https://github.com/rust-bitcoin/rust-bip39) 3.0.0 | 456 in none of these | CC0 1.0 |

Changed from the sources: the dice numbers and the words with a hyphen are gone, and so is every word that insults, that names an illness, a drug, a crime, a death or a body in a way a member would not want to be handed or to read out, that names a people or a faith, and that is a brand. The EFF lists had already left out the profane ones.
