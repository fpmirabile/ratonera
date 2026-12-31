# Contributing

The steps are the same for people and for AI agents. Agents also follow [AGENTS.md](AGENTS.md).

- [Every issue and pull request](#every-issue-and-pull-request)
- [Add your mouse](#add-your-mouse)
- [Report a problem](#report-a-problem)
- [Suggest something](#suggest-something)
- [Change the code](#change-the-code)
- [What gets merged](#what-gets-merged)

## Every issue and pull request

- **Fill in the template.** Without it we close the issue or ask for it again.
- **Readable in less than 2 minutes.**
- **Straight to the point:** what happens, where, and what you want. Anybody should understand it without asking.
- **No AI slop.** AI is welcome if you supervise it and can explain its code. Read what it wrote and cut what says nothing.

## Add your mouse

No programming, about five minutes.

1. Open your mouse in Ratonera and choose "Set up buttons".
2. Press each button once, give it a name, and drag its marker to its place.
3. Write the brand and model, and choose "Done".
4. Click "Edit buttons", then "Share this mouse", and copy the text.
5. Paste it into a new issue: ["My mouse is missing"](https://github.com/fpmirabile/ratonera/issues/new?template=mouse.yml).

No "Set up buttons"? Your mouse has been added already, or Linux shows only its receiver, and then it cannot be added yet. It works all the same.

You prefer a text editor and a pull request? [Add it by hand](docs/adding-a-mouse.md).

## Report a problem

1. Open [an issue](https://github.com/fpmirabile/ratonera/issues/new?template=bug.yml).
2. Say what you did, what you expected and what happened.
3. Run the command that the form shows and paste its output.

A security problem goes [here](SECURITY.md) instead, in private.

## Suggest something

Open [an issue](https://github.com/fpmirabile/ratonera/issues/new/choose) and say what you want to do with your mouse and cannot. Two sentences are enough.

## Change the code

You need [Rust](https://rustup.rs) 1.95, a C compiler and `dbus-daemon`. You do not need a mouse: the tests simulate it.

1. Something large? Ask in an issue first.
2. Fork the repository, clone your fork and make a branch:

   ```sh
   git clone https://github.com/<you>/ratonera
   cd ratonera
   git switch -c fix-scroll-speed
   ```

3. Find the place. [agents/architecture.md](agents/architecture.md) shows what each part does.
4. Make one change. If it fixes a bug, first write a test that fails because of it.
5. While you work, test only the part that you change:

   ```sh
   cargo test -p ratonera-engine
   ```

6. At the end, all of these have to pass:

   ```sh
   cargo fmt --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo clippy -p ratonera-cli -p ratonera-daemon --features real-mice --locked -- -D warnings
   cargo test --workspace --locked
   ```

7. Open a pull request. The title says what it is, because the changelog is made from it:

   | Title | For |
   |---|---|
   | `fix: release the key when the mouse sleeps` | A bug |
   | `feat: scroll by dragging` | Something new |
   | `feat(mouse): add the Razer Viper` | A mouse |
   | `docs: explain profiles` | A text |

   In the text, answer two questions: what changes and why, and how you tried it.

## What gets merged

- **It is safe for the mouse.** Nothing is written to its memory, and the left click always works. [All the rules](agents/safety.md).
- **It is true.** A fact about a mouse says where it comes from. Nobody knows? Write "unknown".
- **It is light.** A new dependency needs a reason.
- **It is one subject.** Two changes are two pull requests.

You publish your work under the [MIT licence](LICENSE), and we keep to the [code of conduct](CODE_OF_CONDUCT.md).
