# Rust

For every change of Rust code. rustfmt and clippy check form and many mistakes; here is only what they do not see. Each rule: what to do, why, and the source in brackets (list at the end).

They are for the code that you write or change. Do not rewrite other code because of them: a cleanup is a pull request of its own, without a change of behaviour [G-SMALL].

## Crates and modules
- **Keep the direction.** `model` depends on none of ours; `engine` only on `model`; `cli` never on `ui`; `ui` on `model` and `ipc`, and on the others only in tests. A new line between two of our crates in a `Cargo.toml` needs a reason in the pull request: it is easy to add and hard to take out [RA-STYLE].
- **What decides does no I/O.** `engine`, `core` and `view` get what happened and return what to do; `shell`, `worker` and `app` do it. So a test needs no thread, no bus and no waiting [M-TEST]. The one exception is the disk, in `core`: `Store`, and `core/own.rs`, which also reads and renames the person's own device files. A client has to hear at once that saving failed.
- **A decider does not import from the module that carries out.** Types that both need stand in a module without `tokio` and `zbus`: `orders` in `daemon`. Otherwise nobody can read or move one without the other.
- **A new crate only for a new rule about dependencies, or for a second user.** Otherwise a module [disagreement 1].
- **Split a file by what changes together, never by its length.** A good part has its own fields and a few methods, like `KeysToHold` and `Touchpads` beside `Core`. Moving half of an `impl` that uses all the fields only hides the size [RP-STRUCT].
- **A new module with parts is `foo.rs` and `foo/bar.rs`, not `foo/mod.rs`:** many files of one name are hard to tell apart [BOOK-7]. The old `mod.rs` files stay.
- **`pub` only for what another module uses.** Fields stay private if the type promises something about them [API: C-STRUCT-PRIVATE].

## Types
- **Make the wrong state impossible to write.** Two `bool`s of which only three combinations make sense are one enum with three names. See `Want` and `Stage` in `daemon/src/native.rs` [API: C-CUSTOM-TYPE].
- **No bare `true` or `false` as an argument** if the call does not say what it means: an enum, or two functions. Fine: `pause(true)`, `lock(on)` [API: C-CUSTOM-TYPE].
- **No `Option<Option<T>>`, and no `None` with a special meaning in an error.** Name the cases.
- **A new kind of id or number gets a type of its own**, like `MouseKey`, `ButtonId` and `ProfileId`. Two `&str` side by side can be swapped, and the compiler says nothing [API: C-NEWTYPE].
- **Check once, where it comes in** (file, bus, mouse, window), and pass on a type that can only be right. Inside, do not check again [BOOK-9].
- **List every case in a `match` on an enum of ours,** without `_`, where a new case needs a decision. Take a struct apart without `..` where a new field must not be forgotten, as `in_file` in `store/settings_file.rs` does.
- **Numbers: `From` and `try_from`.** `as` only for pixels and for bits that are cut off on purpose.

## Errors
- **Ask who uses the error** [M-ERR].
  - Somebody decides by it: a variant of an enum with `thiserror`.
  - It is only shown to a person: `ratonera_ipc::Error::Refused` or `Failed` with a whole sentence.
  - `Result<_, String>` only inside one module, or in `main`.
- **Never compare the text of an error.** If you want to, a variant is missing.
- **`#[from]` or `#[source]` for the cause.** Put its text into yours or return it as `source`, not both, or it is shown twice.
- **Say what failed:** the file, the call. An `io::Error` alone does not name the file [M-ERR].
- **`expect` only for a mistake of ours,** with the reason why it cannot happen. Anything that a file, a mouse, the bus or a person can cause is a `Result` [STD-ERR].
- **`let _ =` on a `Result` needs a comment** that says why it does not matter, unless the receiver of a channel is gone.

## Ownership
- **Borrow in parameters, own in fields:** `&str`, `&Path`, `&[T]`. No `impl AsRef` or `impl Into`: it is compiled once more for each type and helps nobody here [RA-STYLE].
- **`clone` is fine** for settings and names, a few times for each click. Not for each movement of a mouse, and not to silence the borrow checker: then the struct has two jobs, so split it [RP-CLONE, RP-STRUCT].
- **No lifetime in a struct that lives longer than one function,** unless a measurement asks for it [PERF].
- **Measure before you make something faster or smaller,** and write the number into the comment [PERF].

## Functions
- **One level at a time.** A function either decides the order or does the work. If you need headings inside, those are the functions.
- **A long function may stay long** if it is one list without state: `App::connect`, `DeviceSpec::check`, a `match` with a line for each case.
- **No helper for one caller** only to make a function shorter: a block with a name does it [RA-STYLE].
- **More than four parameters? Group those that belong together** in a struct with names [MS: M-INIT-CASCADED].
- **The caller checks the condition,** and the function takes what it needs: `T`, not `Option<T>` [RA-STYLE].

## Threads and async
- **`async` only in `ipc`, `daemon` and `fakes`,** where D-Bus needs it. `engine`, `proto`, `input` and `view` stay without.
- **No lock across `.await`,** and no call to a client, a mouse or a program while a lock is held. `Shared::with` in `host.rs` shows how. `std::sync::Mutex`, not the one of tokio [TOKIO].
- **One owner and messages** before shared state [TOKIO-BRIDGE].
- **Every thread and task has an end,** and somebody who causes it. Each wait for another program has a limit.
- **Nothing that wakes up by itself.** Wait for an event or a known time (`next_deadline`), never look again and again.

## Unsafe
- **There is none, and `forbid` keeps it so.** If something needs it, take a maintained crate that has it, such as `rustix`. Safe code around it can break it too, so it is never "only one line" [NOMICON].

## Dependencies and features
- **Version and features of a crate that two of ours use stand once,** in `[workspace.dependencies]` [CARGO-WS].
- **`default-features = false`, and only what is used.** Say in a comment why the crate is there, and what it costs in size.
- **A feature only adds.** Cargo joins the features of everything it builds together, so one that takes something away breaks others [CARGO-FEAT]. `real-mice` is the only one of ours; another one needs a very good reason.

## Tests
- **Test what a person or a caller can see,** at the edge of the crate: `tests/it/`. Inside the file only for rules that cannot be seen from there [M-TEST].
- **One test program for each crate, `tests/it/main.rs`.** Each further file directly in `tests/` is linked again [M-IT].
- **Many cases, one test:** a table, and a message that names the case.
- **No mock of our own code.** Fakes only for what is outside: mouse, desktop, clock [M-UNIT].
- **No `sleep` to wait for something:** wait until it is so, with a limit. "Nothing happens" is tested with the simulated clock where the code has one.
- **Before you move code, look for the test that would notice a mistake.** If there is none, write it first, as a change of its own [G-SMALL].

## Comments
- **Why, not what:** the reason, the source of a fact, what goes wrong otherwise. Not the history: that is in git.
- **The first lines of a module** say what it decides and what it does not do.
- **A rule that the code cannot show stands in `architecture.md`,** above all what must *not* be there [M-ARCH].
- **`#[expect(lint, reason = "...")]`, not `#[allow]`:** it says so when it is no longer needed [MS: M-LINT-OVERRIDE-EXPECT].

## Not here
- **No trait with one implementation.** Ours have a real one and a fake, or two real ones. Concrete type first, then a generic, `dyn` where it is stored [MS: M-DI-HIERARCHY].
- **No generic parameter with one type,** no builder for a struct with public fields, no macro where a function does it [MS: M-MACRO-LAST-RESORT].
- **Not general before the second case.** Three similar lines are better than a wrong abstraction.
- **No `Deref` to imitate inheritance** [RP-DEREF]. **No `#![deny(warnings)]`** in the code: a new Rust would break the build of everybody; CI does it [RP-DENY].

## Where good sources disagree, and what counts here
1. **Small crates or few.** Microsoft: when in doubt, split. matklad: few layers, a wide graph. Here: nine and one for tests are enough, modules inside.
2. **Tests beside the code or in `tests/`.** matklad: inside for internal crates, because it links less. Microsoft: `tests/` if either works. Here: `tests/it`, one program, so both reasons are met.
3. **Errors.** Microsoft: a struct for each situation. matklad: no enum that collects everything. thiserror makes enums easy. Here: one small enum for each crate, by what the caller can do. No `anyhow`: most of our errors are sentences for a person.
4. **`clippy::pedantic`.** Microsoft turns it on; Clippy itself says to pick single lints [CLIPPY]. Here: single ones, in `Cargo.toml`.
5. **A panic.** Microsoft: the program should stop. Here only that mouse stops: ending would let go of all of them.

## Sources, read in December 2026
API https://rust-lang.github.io/api-guidelines/checklist.html · MS https://microsoft.github.io/rust-guidelines/ · BOOK-7, BOOK-9 https://doc.rust-lang.org/book/ (ch07-05, ch09-03) · STD-ERR https://doc.rust-lang.org/std/error/ · CARGO-WS, CARGO-FEAT https://doc.rust-lang.org/cargo/reference/ (workspaces, features) · CLIPPY https://doc.rust-lang.org/clippy/lints.html · NOMICON https://doc.rust-lang.org/nomicon/working-with-unsafe.html · RP-* https://rust-unofficial.github.io/patterns/ (borrow_clone, deref, deny-warnings, compose-structs) · PERF https://nnethercote.github.io/perf-book/heap-allocations.html · RA-STYLE https://rust-analyzer.github.io/book/contributing/style.html · TOKIO https://docs.rs/tokio/latest/tokio/sync/struct.Mutex.html · TOKIO-BRIDGE https://tokio.rs/tokio/topics/bridging · G-SMALL https://google.github.io/eng-practices/review/developer/small-cls.html · matklad https://matklad.github.io/ : M-ARCH 2021/02/06/ARCHITECTURE.md.html, M-IT 2021/02/27/delete-cargo-integration-tests.html, M-TEST 2021/05/31/how-to-test.html, M-UNIT 2022/07/04/unit-and-integration-tests.html, M-ERR 2020/10/15/study-of-std-io-error.html, crates 2021/08/22/large-rust-workspaces.html and 2021/09/04/fast-rust-builds.html

A rule without a source is ours, from this code.
