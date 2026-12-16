# Safety

Rules that never bend.

- Never start a cloud job, create a cloud resource or spend money without the owner's go-ahead. This covers every training launch, GPU scoring run, virtual machine start and bucket or dataset upload.
- Credentials belong in environment variables or the platform's secret store (e.g. macOS Keychain, Colab Secrets, AWS Secrets Manager) and are never saved to a file, config, commit, or log. When the owner explicitly shares a scoped `HF_TOKEN` with a cloud session, that session may use it in memory / environment for the requested run, without persisting or logging it.
- Whoever writes or generates training data never opens the validation or test gold.
- A sealed Locker value that is stored never reaches the model: not in a prompt, a tool result or training data. A reveal in Chat is shown by the core on the card after the owner check, not by the model. The one secret the model may see is one the member typed into Chat ([keep-protect](../product/rulings/keep-protect.md)).
- Training data is fully synthetic (English primary, plus a thin multilingual template slice matching the v0 recognizer locale packs: en, es, fr, de, hi).
