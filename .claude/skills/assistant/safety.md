# Safety

Rules that never bend.

- Never start a cloud job, create a cloud resource or spend money without the owner's go-ahead. This covers every training launch, GPU scoring run, virtual machine start and bucket or dataset upload.
- Credentials belong in environment variables or the platform's secret store (e.g. macOS Keychain, Colab Secrets, AWS Secrets Manager) and are never saved to a file, config, commit, or log. When the owner explicitly shares a scoped `HF_TOKEN` with a cloud session, that session may use it in memory / environment for the requested run, without persisting or logging it.
- Whoever writes or generates training data never opens the validation or test gold.
- Keep stored Locker values out of prompts, tool results, transcripts and training data. An eligible stored card can reveal a value locally after the owner check. A value the member types is chat input. The [text classifier](locker.md) handles recognized requests before generation, but arbitrary text, images and OCR cannot be assumed private from the on-device model. Use Locker for secret entry.
- Training data is English only and fully synthetic.
