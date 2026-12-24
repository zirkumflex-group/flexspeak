import SwiftUI

/// Signing in to the collection server, in the page's place: a strip of five steps over one
/// card, each with a title, one line of explanation and a single default button.
struct SignInView: View {
    @Environment(Monster.self) private var monster
    @State private var email = ""
    @State private var code = ""
    @State private var username = ""
    @FocusState private var typing: Bool

    private let steps = ["Email", "Code", "Passkey", "Username", "Identity"]

    var body: some View {
        let gate = monster.gate ?? Gate(step: "email")
        ScrollView {
            VStack(spacing: 20) {
                if gate.asked != true {
                    strip(current: steps.firstIndex { $0.lowercased() == gate.step } ?? 0)
                }
                VStack(alignment: .leading, spacing: 14) {
                    switch gate.step {
                    case "code": codeStep(gate)
                    case "passkey": passkeyStep(gate)
                    case "username": usernameStep(gate)
                    case "identity": identityStep(gate)
                    default: emailStep
                    }
                    if let problem = monster.problem {
                        Text(problem).font(.footnote).foregroundStyle(Palette.poor)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .card(padding: 18)
            }
            .padding(16)
            .frame(maxWidth: 460)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
    }

    private func strip(current: Int) -> some View {
        HStack(spacing: 6) {
            ForEach(Array(steps.enumerated()), id: \.offset) { index, name in
                VStack(spacing: 6) {
                    Text("\(index + 1)")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(index == current ? Palette.onAccent : Palette.muted)
                        .frame(width: 26, height: 26)
                        .background(index == current ? Palette.accent : Palette.raised, in: Circle())
                    Text(name)
                        .font(.caption2)
                        .foregroundStyle(index == current ? Palette.text : Palette.faint)
                }
                .frame(maxWidth: .infinity)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Step \(current + 1) of \(steps.count): \(steps[current])")
    }

    private func heading(_ title: String, _ detail: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.headline).foregroundStyle(Palette.text)
            Text(detail).font(.subheadline).foregroundStyle(Palette.muted)
        }
    }

    private func field(_ prompt: String, text: Binding<String>) -> some View {
        TextField(prompt, text: text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .focused($typing)
            .foregroundStyle(Palette.text)
            .padding(.horizontal, 12)
            .frame(minHeight: 44)
            .background(Palette.recess, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
    }

    private func primary(_ title: String, waiting: String = "Sending…", action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(monster.busy ? waiting : title)
                .fontWeight(.semibold)
                .frame(maxWidth: .infinity, minHeight: 34)
                .foregroundStyle(Palette.onAccent)
        }
        .prominentButton()
        .disabled(monster.busy)
    }

    @ViewBuilder
    private var emailStep: some View {
        heading("Sign in", "Your cans, cards and caffeine are kept with your account. Enter your email address and you'll get a code.")
        field("you@example.com", text: $email)
            .keyboardType(.emailAddress)
            // As a user name, so a password manager offers the account's address.
            .textContentType(.username)
            .accessibilityIdentifier("email")
        primary("Send Code") { monster.send(["type": "sendCode", "email": email]) }
        Button("Sign In With a Passkey") { monster.send(["type": "passkeySignIn"]) }
            .font(.subheadline)
            .disabled(monster.busy)
    }

    @ViewBuilder
    private func codeStep(_ gate: Gate) -> some View {
        heading("Enter the code", "A six-digit code is on its way to \(gate.email ?? "you").\(gate.resent == true ? " A new one was sent." : "")")
        field("123456", text: $code)
            .keyboardType(.numberPad)
            .textContentType(.oneTimeCode)
            .font(.title3.monospacedDigit())
            .accessibilityIdentifier("code")
        if gate.wrong == true {
            Text("That code isn't right.\(gate.triesLeft.map { " \($0) \($0 == 1 ? "try" : "tries") left." } ?? "")")
                .font(.footnote)
                .foregroundStyle(Palette.poor)
        }
        primary("Continue", waiting: "Checking…") { monster.send(["type": "checkCode", "code": code]) }
        HStack {
            Button("Send Again") { monster.send(["type": "sendAgain"]) }
            Spacer()
            Button("Another Address") {
                code = ""
                monster.send(["type": "otherAddress"])
            }
        }
        .font(.subheadline)
        .disabled(monster.busy)
    }

    @ViewBuilder
    private func passkeyStep(_ gate: Gate) -> some View {
        switch gate.kind {
        case "create":
            heading("Make a passkey", "A passkey signs you in next time with Face ID, and no code. It is made on a page from the collection server.")
        case "confirm":
            heading("Use your passkey", "This account has a passkey. Confirm with it on a page from the collection server.")
        default:
            heading("Sign in with a passkey", "Use the passkey you made before, on a page from the collection server.")
        }
        if gate.waiting == true {
            HStack(spacing: 10) {
                ProgressView()
                Text("Waiting for the passkey page…").font(.subheadline).foregroundStyle(Palette.muted)
            }
            HStack {
                Button("Open Again") { monster.send(["type": "openPasskey"]) }
                Spacer()
                Button("Cancel") { monster.send(["type": "cancelPasskey"]) }
            }
            .font(.subheadline)
        } else {
            primary("Open the Passkey Page", waiting: "Opening…") { monster.send(["type": "openPasskey"]) }
            Button("Cancel") { monster.send(["type": "cancelPasskey"]) }.font(.subheadline)
        }
    }

    @ViewBuilder
    private func usernameStep(_ gate: Gate) -> some View {
        heading(gate.asked == true ? "Change your username" : "Choose a username", "This is what others see on the leaderboard. Your email address stays private.")
        field("Username", text: $username)
            .accessibilityIdentifier("username")
            .onAppear { username = monster.needsName ? "" : monster.username }
        primary(gate.asked == true ? "Save" : "Continue", waiting: "Saving…") {
            monster.send(["type": "saveName", "name": username])
        }
        Button(gate.asked == true ? "Cancel" : "Skip for Now") { monster.send(["type": "keepName"]) }
            .font(.subheadline)
            .disabled(monster.busy)
    }

    @ViewBuilder
    private func identityStep(_ gate: Gate) -> some View {
        heading("Link your TeamSpeak identity", "With it linked, people in your channel see the cards you open and the caffeine beside your name.")
        let identities = gate.identities ?? []
        VStack(spacing: 0) {
            ForEach(Array(identities.enumerated()), id: \.offset) { index, identity in
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(identity.name.isEmpty ? identity.source : identity.name)
                            .foregroundStyle(Palette.text)
                        Text(identity.source).font(.caption).foregroundStyle(Palette.faint)
                    }
                    Spacer()
                    if identity.linked {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(Palette.good)
                            .accessibilityLabel("Linked")
                    } else {
                        Button("Link") { monster.send(["type": "link", "index": index]) }
                            .buttonStyle(Toned())
                            .disabled(monster.busy)
                    }
                }
                .frame(minHeight: 48)
            }
            if identities.isEmpty {
                Text("No identity found yet. It is made the first time you connect to a server.")
                    .font(.footnote)
                    .foregroundStyle(Palette.muted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 8)
            }
        }
        .padding(.horizontal, 12)
        .background(Palette.recess, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        primary("Continue", waiting: "Linking…") { monster.send(["type": "enter"]) }
    }
}
