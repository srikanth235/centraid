# Shell scripts and hooks

Use the [Google Shell Style Guide](https://google.github.io/styleguide/shellguide.html) for Bash. Follow the interpreter declared by each file. The [pre-commit hook](../../../.githooks/pre-commit) must stay portable to POSIX `sh`. Check Bash features against the platforms that actually run the script.

- Quote expansions, pass arguments individually and use `"$@"` for forwarding. Use Bash arrays for constructed argument lists in Bash scripts. Avoid parsing `ls` output, `eval` and interpolating untrusted values into shell source.
- Check failures explicitly, especially in pipelines and conditional commands. Clean up only scratch paths owned by the script. Keep secrets out of command traces, arguments and logs.
- Use the declared interpreter’s syntax check and exercise failure paths with isolated fixtures. Include spaces and leading hyphens in filename tests. Keep shared repository automation in [xtask](../../../crates/xtask/).
