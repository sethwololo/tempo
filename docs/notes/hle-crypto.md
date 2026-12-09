# Cryptography

How hle answers the title's `bcrypt` imports.

## The title opens the random number provider, fills a buffer and closes it

The function at +0x216b40b calls the import `bcrypt!BCryptOpenAlgorithmProvider` with a local for
the handle, the UTF-16 string `RNG` (at +0x678d2ae), null and 0; when the status is not negative,
`bcrypt!BCryptGenRandom` with the handle, its buffer, its length and 0; then
`bcrypt!BCryptCloseAlgorithmProvider` with the handle and 0. The executable imports these three
functions from `bcrypt` and no others.

The three are the Windows API of the same names: `L"RNG"` is `BCRYPT_RNG_ALGORITHM`, the
random-number generator; `BCryptGenRandom(hAlgorithm, pbBuffer, cbBuffer, dwFlags)` fills the
buffer; the status is an `NTSTATUS`.

Source: observed: the title disassembled at +0x216b40b..+0x216b45f, its import table
(`tempo imports`) and the trap in the run's log (`bcrypt!BCryptOpenAlgorithmProvider, called from
<exe>+0x216b436`); public:
https://learn.microsoft.com/en-us/windows/win32/api/bcrypt/nf-bcrypt-bcryptopenalgorithmprovider,
https://learn.microsoft.com/en-us/windows/win32/api/bcrypt/nf-bcrypt-bcryptgenrandom,
https://learn.microsoft.com/en-us/windows/win32/api/bcrypt/nf-bcrypt-bcryptclosealgorithmprovider,
https://learn.microsoft.com/en-us/windows/win32/seccng/cng-algorithm-identifiers.
Used by: `tempo_hle::bcrypt`, which binds the host's three functions.
