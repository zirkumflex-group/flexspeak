import Charts
import SafariServices
import SwiftUI

/// The Monster page: signing in, then the caffeine in you, adding a can, your board, your
/// cards and the leaderboard, as on desktop but laid out for a phone.
struct MonsterView: View {
    @Environment(Monster.self) private var monster
    @Environment(\.dismiss) private var dismiss
    @State private var adding = false
    @State private var showingLeaderboard = false

    var body: some View {
        @Bindable var monster = monster
        NavigationStack {
            Group {
                if !monster.online {
                    ContentUnavailableView(
                        "No collection server",
                        systemImage: "icloud.slash",
                        description: Text("This build keeps no collection.")
                    )
                } else if monster.gate != nil || !monster.signedIn {
                    SignInView()
                } else {
                    page
                }
            }
            .background(Palette.canvas.ignoresSafeArea())
            .navigationTitle("Monster")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if monster.signedIn, monster.gate == nil {
                        Button { showingLeaderboard = true } label: {
                            Image(systemName: "trophy")
                        }
                        .accessibilityLabel("Leaderboard")
                    }
                }
                ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } }
            }
            .navigationDestination(isPresented: $showingLeaderboard) { LeaderboardView() }
        }
        .tint(Palette.accent)
        .sheet(isPresented: $adding) { AddCanView() }
        .sheet(item: $monster.browsing) { url in
            SafariPage(url: url).ignoresSafeArea()
        }
        .fullScreenCover(item: $monster.revealing) { can in
            RevealView(can: can)
        }
        .onChange(of: showingLeaderboard) { _, showing in
            monster.send(["type": showing ? "leaderboard" : "overview"])
        }
    }

    private var page: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                CaffeineWell()
                Button { adding = true } label: {
                    Label("Add a Can", systemImage: "plus")
                        .fontWeight(.semibold)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .foregroundStyle(Palette.onAccent)
                }
                .prominentButton()
                .disabled(monster.adding || monster.loading)
                if let failure = monster.addFailure {
                    Text(failure).font(.footnote).foregroundStyle(Palette.poor)
                }
                Overline("Your board")
                BoardFigures(board: monster.board)
                Overline("Collection · \(monster.cans.count)")
                if monster.loading, monster.cans.isEmpty {
                    ProgressView().frame(maxWidth: .infinity).padding()
                } else if monster.cans.isEmpty {
                    Text("No cans yet. Add the one in your hand.")
                        .font(.footnote)
                        .foregroundStyle(Palette.muted)
                        .padding(.horizontal, 8)
                } else {
                    CardGrid(cans: monster.cans)
                }
                CaffeineOptions()
                account
            }
            .padding(16)
        }
    }

    private var account: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text("Signed in").font(.caption).foregroundStyle(Palette.faint)
                Text(monster.username).font(.footnote).foregroundStyle(Palette.muted).lineLimit(1)
            }
            Spacer()
            Button(monster.needsName ? "Choose Username" : "Change Username") {
                monster.send(["type": "rename"])
            }
            .buttonStyle(Toned())
            .disabled(monster.username.isEmpty)
            Button("Sign Out") { monster.send(["type": "signOut"]) }
                .buttonStyle(Toned(tone: .danger))
        }
        .card()
    }
}

extension URL: @retroactive Identifiable {
    public var id: String { absoluteString }
}

/// The collection server's passkey page, inside the app. It says when it is done; the app
/// asks the server meanwhile and puts the page away once it is.
private struct SafariPage: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> SFSafariViewController {
        SFSafariViewController(url: url)
    }

    func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}

/// The caffeine in you now, when it reaches sleep-ready, and the curve: what has happened as a
/// line over a fill up to now, what is projected fainter and without one.
private struct CaffeineWell: View {
    @Environment(Monster.self) private var monster

    private struct Point: Identifiable {
        let at: Date
        let mg: Double
        var id: Date { at }
    }

    var body: some View {
        let curve = monster.caffeine
        let now = Date(timeIntervalSince1970: TimeInterval(curve.now))
        let points = curve.points.enumerated().map { index, mg in
            Point(at: Date(timeIntervalSince1970: TimeInterval(curve.from + index * curve.step)), mg: mg)
        }
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Text("Caffeine").font(.subheadline.weight(.semibold)).foregroundStyle(Palette.text)
                Spacer()
                Text("\(Int(curve.mg.rounded())) mg")
                    .font(.title2.weight(.semibold).monospacedDigit())
                    .foregroundStyle(Palette.text)
            }
            if points.contains(where: { $0.mg >= 1 }) {
                Chart {
                    ForEach(points.filter { $0.at <= now }) { point in
                        AreaMark(x: .value("Time", point.at), y: .value("mg", point.mg))
                            .foregroundStyle(Palette.accent.opacity(0.12))
                        LineMark(x: .value("Time", point.at), y: .value("mg", point.mg), series: .value("Part", "past"))
                            .foregroundStyle(Palette.accent)
                    }
                    ForEach(points.filter { $0.at >= now }) { point in
                        LineMark(x: .value("Time", point.at), y: .value("mg", point.mg), series: .value("Part", "ahead"))
                            .foregroundStyle(Palette.accent.opacity(0.45))
                    }
                    if monster.lowNotice {
                        RuleMark(y: .value("Low", Double(monster.lowMg)))
                            .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 4]))
                            .foregroundStyle(Palette.wash(0.3))
                    }
                    PointMark(x: .value("Time", now), y: .value("mg", curve.mg))
                        .foregroundStyle(Palette.accent)
                }
                .chartXAxis {
                    AxisMarks(values: .stride(by: .hour, count: 6)) { _ in
                        AxisGridLine().foregroundStyle(Palette.hairline)
                        AxisValueLabel(format: .dateTime.hour()).foregroundStyle(Palette.faint)
                    }
                }
                .chartYAxis {
                    AxisMarks(position: .leading, values: .automatic(desiredCount: 3)) { _ in
                        AxisGridLine().foregroundStyle(Palette.hairline)
                        AxisValueLabel().foregroundStyle(Palette.faint)
                    }
                }
                .frame(height: 120)
                Text(summary(curve))
                    .font(.caption)
                    .foregroundStyle(Palette.faint)
            } else {
                Text("No caffeine left from your cans.")
                    .font(.footnote)
                    .foregroundStyle(Palette.muted)
            }
        }
        .padding(14)
        .background(Palette.recess, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }

    private func summary(_ curve: CaffeineCurve) -> String {
        let time = { (seconds: Int) in
            Date(timeIntervalSince1970: TimeInterval(seconds)).formatted(date: .omitted, time: .shortened)
        }
        var parts: [String] = []
        if let low = curve.lowAt { parts.append("Under \(monster.lowMg) mg at \(time(low))") }
        if let sleep = curve.sleepAt {
            parts.append("sleep-ready at \(time(sleep))")
        } else {
            parts.append("sleep-ready now")
        }
        let line = parts.joined(separator: " · ")
        return line.prefix(1).uppercased() + line.dropFirst()
    }
}

/// Your board's figures, in even columns.
struct BoardFigures: View {
    let board: Board

    var body: some View {
        let figures: [(String, String)] = [
            ("\(board.total)", "Cans"),
            ("\(board.flavours)", "Flavours"),
            ("\(board.currentStreak)", "Day streak"),
            ("\(board.longestStreak)", "Longest streak"),
            ("\(board.longestBreak)", "Longest break"),
            ("\(board.bestDay)", "Best day"),
            (String(format: "%.1f l", board.litres), "Drunk"),
            (String(format: "%.1f g", board.caffeineG), "Caffeine"),
            ("≈\(board.sugarG / 3)", "Sugar cubes"),
            ("≈\(board.kcal)", "kcal"),
        ]
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 5), spacing: 14) {
            ForEach(figures, id: \.1) { value, label in
                VStack(spacing: 2) {
                    Text(value)
                        .font(.headline.monospacedDigit())
                        .foregroundStyle(Palette.text)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                    Text(label)
                        .font(.caption2)
                        .foregroundStyle(Palette.faint)
                        .lineLimit(2)
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity)
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.vertical, 14)
        .padding(.horizontal, 8)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }
}

/// The newest cards first, 48 at a time.
struct CardGrid: View {
    let cans: [Can]
    @State private var shown = 48

    var body: some View {
        let newest = Array(cans.reversed().prefix(shown))
        VStack(spacing: 12) {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: 3), spacing: 10) {
                ForEach(newest) { can in
                    CardView(can: can)
                }
            }
            if cans.count > shown {
                Button("Show \(min(48, cans.count - shown)) More") { shown += 48 }
                    .buttonStyle(Toned())
            }
        }
    }
}

/// One card: the can in its flavour's colours on a fixed dark cabinet, edged in its rarity's
/// colour. Rarity colours are light, and vanish on a pale panel, so the cabinet is dark in
/// every theme, as on desktop.
struct CardView: View {
    @Environment(Monster.self) private var monster
    let can: Can
    var large = false

    var body: some View {
        let flavour = monster.flavour(can.flavour)
        let palette = flavour?.palette ?? [0x101114, 0x8EA8FF, 0xFFFFFF, 0x8EA8FF]
        let rarity = monster.rarity(can.rarity)
        let edge = Color(rgb: rarity?.color ?? 0xA3A9B3)
        VStack(spacing: large ? 14 : 6) {
            CanShape(palette: palette)
                .frame(width: large ? 74 : 34, height: large ? 132 : 60)
                .shadow(color: edge.opacity(can.rarity == "common" ? 0 : 0.55), radius: large ? 18 : 8)
            VStack(spacing: 1) {
                Text(flavour?.name ?? can.flavour)
                    .font(large ? .headline : .caption2.weight(.semibold))
                    .foregroundStyle(.white)
                    .lineLimit(large ? 2 : 1)
                    .minimumScaleFactor(0.7)
                    .multilineTextAlignment(.center)
                Text("\(rarity?.name ?? "") · #\(can.id)")
                    .font(large ? .subheadline : .system(size: 9))
                    .foregroundStyle(edge)
                    .lineLimit(1)
            }
        }
        .padding(large ? 24 : 8)
        .frame(maxWidth: .infinity)
        .background(
            LinearGradient(
                colors: [Color(rgb: palette[0]), Color(rgb: 0x0B0C10)], startPoint: .top, endPoint: .bottom
            ),
            in: RoundedRectangle(cornerRadius: large ? 22 : 12, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: large ? 22 : 12, style: .continuous)
                .strokeBorder(edge.opacity(can.rarity == "common" ? 0.35 : 0.9), lineWidth: large ? 2 : 1)
        )
        .accessibilityElement(children: .combine)
    }
}

/// A can drawn plainly: its body in the flavour's main colour, a band in its second, and a
/// highlight down one side.
private struct CanShape: View {
    let palette: [UInt32]

    var body: some View {
        GeometryReader { box in
            let width = box.size.width
            ZStack {
                RoundedRectangle(cornerRadius: width * 0.16, style: .continuous)
                    .fill(Color(rgb: palette[1]))
                Rectangle()
                    .fill(Color(rgb: palette[3]))
                    .frame(height: box.size.height * 0.2)
                    .offset(y: box.size.height * 0.08)
                Capsule()
                    .fill(Color(rgb: palette[2]).opacity(0.5))
                    .frame(width: width * 0.12)
                    .padding(.vertical, box.size.height * 0.14)
                    .offset(x: -width * 0.26)
                VStack {
                    Capsule().fill(.white.opacity(0.35)).frame(height: box.size.height * 0.05)
                    Spacer()
                    Capsule().fill(.black.opacity(0.3)).frame(height: box.size.height * 0.05)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: width * 0.16, style: .continuous))
        }
    }
}

/// The card just added opens: face down first, the same for every card, then its rarity.
private struct RevealView: View {
    @Environment(Monster.self) private var monster
    @Environment(\.dismiss) private var dismiss
    let can: Can
    @State private var faceUp = false

    var body: some View {
        ZStack {
            Color.black.opacity(0.92).ignoresSafeArea()
            VStack(spacing: 24) {
                ZStack {
                    if faceUp {
                        CardView(can: can, large: true).transition(.opacity)
                    } else {
                        RoundedRectangle(cornerRadius: 22, style: .continuous)
                            .fill(Color(rgb: 0x16181E))
                            .overlay(
                                Image(systemName: "questionmark")
                                    .font(.system(size: 54, weight: .bold))
                                    .foregroundStyle(.white.opacity(0.25))
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 22, style: .continuous)
                                    .strokeBorder(.white.opacity(0.2), lineWidth: 2)
                            )
                            .frame(height: 260)
                    }
                }
                .frame(width: 220)
                .rotation3DEffect(.degrees(faceUp ? 0 : 180), axis: (x: 0, y: 1, z: 0))
                Text(faceUp ? "Tap to continue" : "Opening…")
                    .font(.footnote)
                    .foregroundStyle(.white.opacity(0.6))
            }
        }
        .contentShape(Rectangle())
        .onTapGesture {
            // A tap skips the wait, and a second one leaves.
            if faceUp { dismiss() } else { turn() }
        }
        .task {
            try? await Task.sleep(for: .seconds(1.6))
            turn()
        }
    }

    private func turn() {
        guard !faceUp else { return }
        withAnimation(.spring(duration: 0.6)) { faceUp = true }
        UINotificationFeedbackGenerator().notificationOccurred(can.rarity == "common" ? .success : .warning)
    }
}

/// What the estimate does outside the page; kept here, since Settings doesn't know the page.
private struct CaffeineOptions: View {
    @Environment(Monster.self) private var monster

    var body: some View {
        @Bindable var monster = monster
        VStack(alignment: .leading, spacing: 0) {
            Toggle("Show caffeine beside names", isOn: $monster.besideNames).padding(.vertical, 8)
            Palette.hairline.frame(height: 1)
            Toggle("Warn when caffeine runs low", isOn: $monster.lowNotice).padding(.vertical, 8)
            if monster.lowNotice {
                HStack {
                    Slider(value: Binding(
                        get: { Double(monster.lowMg) }, set: { monster.lowMg = Int($0) }
                    ), in: 20...200, step: 10)
                    Text("\(monster.lowMg) mg").font(.footnote.monospacedDigit()).foregroundStyle(Palette.muted)
                        .frame(width: 60, alignment: .trailing)
                }
                .padding(.bottom, 8)
            }
            Palette.hairline.frame(height: 1)
            Toggle("Use my weight", isOn: $monster.useWeight).padding(.vertical, 8)
            if monster.useWeight {
                HStack {
                    Slider(value: Binding(
                        get: { Double(monster.weightKg) }, set: { monster.weightKg = Int($0) }
                    ), in: 40...150, step: 1)
                    Text("\(monster.weightKg) kg").font(.footnote.monospacedDigit()).foregroundStyle(Palette.muted)
                        .frame(width: 60, alignment: .trailing)
                }
                Text(String(format: "Half of it is gone after %.1f hours. Your weight stays on this phone.", monster.caffeine.halfLife))
                    .font(.caption)
                    .foregroundStyle(Palette.faint)
                    .padding(.bottom, 8)
            }
        }
        .font(.subheadline)
        .foregroundStyle(Palette.text)
        .tint(Palette.accent)
        .card(padding: 14)
    }
}

/// Adding a can is one tap and a yes: a search over the flavours, your favourites first.
private struct AddCanView: View {
    @Environment(Monster.self) private var monster
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var all = false
    @State private var picked: Flavour?

    var body: some View {
        NavigationStack {
            ScrollView {
                let offered = monster.offered(query)
                let drunk = offered.filter { $0.count > 0 }.prefix(6)
                let rest = offered.filter { entry in
                    !drunk.contains { $0.flavour.id == entry.flavour.id }
                        && (all || !query.isEmpty || entry.flavour.common)
                }
                VStack(alignment: .leading, spacing: 6) {
                    if !drunk.isEmpty {
                        Overline("Your favourites")
                        chips(Array(drunk))
                    }
                    Overline(query.isEmpty ? "Popular flavours" : "Flavours")
                    chips(rest)
                    if query.isEmpty {
                        Button(all ? "Show Fewer" : "Show All Flavours") { all.toggle() }
                            .buttonStyle(Toned())
                            .padding(.top, 8)
                    }
                }
                .padding(16)
            }
            .background(Palette.canvas.ignoresSafeArea())
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search flavours")
            .navigationTitle("Add a Can")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Cancel") { dismiss() } }
            .confirmationDialog(
                "Add a can of \(picked?.name ?? "")?", isPresented: Binding(
                    get: { picked != nil }, set: { if !$0 { picked = nil } }
                ), titleVisibility: .visible
            ) {
                Button("Add Can") {
                    if let picked { monster.add(picked) }
                    dismiss()
                }
                Button("Cancel", role: .cancel) { picked = nil }
            } message: {
                Text("A can, once added, stays in your collection.")
            }
        }
        .tint(Palette.accent)
    }

    private func chips(_ entries: [(flavour: Flavour, count: Int)]) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 8)], spacing: 8) {
            ForEach(entries, id: \.flavour.id) { entry in
                Button { picked = entry.flavour } label: {
                    HStack(spacing: 8) {
                        RoundedRectangle(cornerRadius: 3)
                            .fill(Color(rgb: entry.flavour.palette[1]))
                            .frame(width: 12, height: 16)
                        Text(entry.flavour.name)
                            .font(.subheadline)
                            .foregroundStyle(Palette.text)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        if entry.count > 0 {
                            Text("\(entry.count)").font(.caption.monospacedDigit()).foregroundStyle(Palette.faint)
                        }
                    }
                    .padding(.horizontal, 10)
                    .frame(minHeight: 40)
                    .background(Palette.recess, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
                }
                .buttonStyle(.plain)
            }
        }
    }
}

/// Everyone who shows on the leaderboard, by collection, legendaries or flavours.
private struct LeaderboardView: View {
    @Environment(Monster.self) private var monster
    @State private var person: Standing?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Picker("Ranking", selection: Binding(
                    get: { monster.ranking }, set: { monster.send(["type": "rank", "by": $0]) }
                )) {
                    Text("Collection").tag("collection")
                    Text("Legendary").tag("legendary")
                    Text("Flavours").tag("flavours")
                }
                .pickerStyle(.segmented)
                if let problem = monster.peopleProblem {
                    Text(problem).font(.footnote).foregroundStyle(Palette.poor)
                }
                if monster.peopleLoading, monster.people.isEmpty {
                    ProgressView().frame(maxWidth: .infinity).padding()
                }
                VStack(spacing: 0) {
                    ForEach(Array(monster.people.enumerated()), id: \.element.id) { place, row in
                        Button { person = row } label: {
                            HStack(spacing: 12) {
                                Text("\(place + 1)")
                                    .font(.subheadline.weight(.semibold).monospacedDigit())
                                    .foregroundStyle(medal(place))
                                    .frame(width: 26)
                                ServerTile(name: row.name, size: 32)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(row.you ? "\(row.name) (you)" : row.name)
                                        .foregroundStyle(Palette.text)
                                        .lineLimit(1)
                                    Text("\(row.cards) cards · \(row.legendary) legendary · \(row.flavours) flavours")
                                        .font(.caption)
                                        .foregroundStyle(Palette.faint)
                                        .lineLimit(1)
                                }
                                Spacer(minLength: 4)
                                Text("\(score(row))")
                                    .font(.subheadline.monospacedDigit())
                                    .foregroundStyle(Palette.muted)
                                Image(systemName: "chevron.right").font(.caption).foregroundStyle(Palette.faint)
                            }
                            .frame(minHeight: 56)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        if place < monster.people.count - 1 { Palette.hairline.frame(height: 1) }
                    }
                }
                .padding(.horizontal, 12)
                .background(Palette.recess, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                Toggle("Hide me from the leaderboard", isOn: Binding(
                    get: { monster.hidden }, set: { monster.send(["type": "hide", "hidden": $0]) }
                ))
                .font(.subheadline)
                .foregroundStyle(Palette.text)
                .card(padding: 14)
            }
            .padding(16)
        }
        .background(Palette.canvas.ignoresSafeArea())
        .navigationTitle("Leaderboard")
        .navigationBarTitleDisplayMode(.inline)
        .navigationDestination(item: $person) { row in PersonView(row: row) }
    }

    private func score(_ row: Standing) -> Int {
        switch monster.ranking {
        case "legendary": row.legendary
        case "flavours": row.flavours
        default: row.cards
        }
    }

    /// The top three take the Legendary gold, a silver and a bronze.
    private func medal(_ place: Int) -> Color {
        switch place {
        case 0: Color(rgb: 0xFFB02E)
        case 1: Color(rgb: 0xC8CDD6)
        case 2: Color(rgb: 0xCD8B5A)
        default: Palette.faint
        }
    }
}

extension Standing: Hashable {
    func hash(into hasher: inout Hasher) { hasher.combine(user) }
}

/// Someone's board, opened from the leaderboard: the same parts as your own, to read only.
private struct PersonView: View {
    @Environment(Monster.self) private var monster
    let row: Standing

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                if let visit = monster.visit, visit.user == row.user {
                    if let problem = visit.problem {
                        Text(problem).font(.footnote).foregroundStyle(Palette.poor)
                    } else if visit.loading {
                        ProgressView().frame(maxWidth: .infinity).padding()
                    } else {
                        if let board = visit.board { BoardFigures(board: board) }
                        Overline("Collection · \(monster.visitCans.count)")
                        CardGrid(cans: monster.visitCans)
                    }
                } else {
                    ProgressView().frame(maxWidth: .infinity).padding()
                }
            }
            .padding(16)
        }
        .background(Palette.canvas.ignoresSafeArea())
        .navigationTitle(row.name)
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { monster.send(["type": "person", "user": row.user]) }
        .onDisappear { monster.send(["type": "leaderboard"]) }
    }
}
