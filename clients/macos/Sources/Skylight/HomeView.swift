import SkylightCore
import SwiftUI

/// Start page: the user's hosts, and the ones on the local network.
struct HomeView: View {
  /// Why a stream did not start or ended by itself.
  private struct Problem {
    let host: SavedHost
    let title: String
    let text: String
    let pairAgain: Bool
  }

  @State private var store = HostStore()
  @State private var stream: StreamController?
  @State private var connecting: SavedHost.ID?
  @State private var pairing: SavedHost?
  @State private var adding = false
  @State private var problem: Problem?
  @State private var removing: SavedHost?
  @State private var renaming: SavedHost?
  @State private var newName = ""

  var body: some View {
    ScrollView {
      GlassEffectContainer(spacing: 16) {
        VStack(alignment: .leading, spacing: 28) {
          if !store.hosts.isEmpty { section("Your Hosts") { ForEach(store.hosts, content: card) } }
          if !store.found.isEmpty { section("On Your Network") { ForEach(store.found, content: card) } }
        }
        .padding(24)
        .frame(maxWidth: .infinity, alignment: .leading)
      }
    }
    .overlay { if store.hosts.isEmpty && store.found.isEmpty { empty } }
    .frame(minWidth: 520, minHeight: 360)
    .containerBackground(for: .window) { Sky() }
    .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
    .toolbar {
      Button("Add Host", systemImage: "plus") { adding = true }
        .keyboardShortcut("n")
        .help("Add a host by its address")
      SettingsLink { Label("Settings", systemImage: "gearshape") }
    }
    .task { await store.watch() }
    .task { startTest() }
    .sheet(isPresented: $adding) {
      AddHostView { address in pairing = SavedHost(name: address.host, address: address) }
    }
    .sheet(item: $pairing) { host in PairView(host: host, store: store, onPaired: paired) }
    .alert(problem?.title ?? "", isPresented: isPresent($problem), presenting: problem) { problem in
      if problem.pairAgain { Button("Pair Again") { pairing = problem.host } }
      Button(problem.pairAgain ? "Cancel" : "OK", role: .cancel) {}
    } message: { Text($0.text) }
    .alert("Remove “\(removing?.name ?? "")”?", isPresented: isPresent($removing), presenting: removing) { host in
      Button("Remove", role: .destructive) { store.remove(host) }
      Button("Cancel", role: .cancel) {}
    } message: { _ in Text("You need a new pairing code to use it from this Mac again.") }
    .alert("Rename Host", isPresented: isPresent($renaming), presenting: renaming) { host in
      TextField("Name", text: $newName)
      Button("Rename") { store.rename(host, to: newName) }
      Button("Cancel", role: .cancel) {}
    }
  }

  private func isPresent<Value>(_ value: Binding<Value?>) -> Binding<Bool> {
    Binding(get: { value.wrappedValue != nil }, set: { if !$0 { value.wrappedValue = nil } })
  }

  private func section(_ title: LocalizedStringKey, @ViewBuilder cards: () -> some View) -> some View {
    VStack(alignment: .leading, spacing: 12) {
      Text(title).font(.headline).foregroundStyle(.secondary).accessibilityAddTraits(.isHeader)
      LazyVGrid(columns: [GridItem(.adaptive(minimum: 200, maximum: 280), spacing: 16)], alignment: .leading, spacing: 16, content: cards)
    }
  }

  private var empty: some View {
    ContentUnavailableView {
      Label("No Hosts Yet", systemImage: "desktopcomputer")
    } description: {
      Text("Hosts on your network show up here by themselves. You can also add one by its address.")
    } actions: {
      Button("Add Host") { adding = true }.buttonStyle(.glassProminent).controlSize(.large)
    }
  }

  private func card(_ host: SavedHost) -> some View {
    let online = store.online.contains(host.address)
    let status = connecting == host.id ? "Connecting…" : host.fingerprint == nil ? "Not paired" : online ? "Online" : "Offline"
    return HostCard(name: host.name, address: host.address.display, status: status, lit: online, locked: host.fingerprint == nil, busy: connecting == host.id) {
      open(host)
    }
    .disabled(stream != nil)
    .contextMenu {
      Button("Connect") { open(host) }.disabled(stream != nil || host.fingerprint == nil)
      Button(host.fingerprint == nil ? "Pair…" : "Pair Again…") { pairing = host }
      Button("Rename…") {
        newName = host.name
        renaming = host
      }
      Picker("Data limit", selection: Binding(get: { host.limitMbps }, set: { store.setLimit($0, for: host) })) {
        Text("As in Settings").tag(Int?.none)
        ForEach(StreamSettings.limits, id: \.self) { Text("\($0) Mbps").tag(Int?.some($0)) }
      }
      .pickerStyle(.menu)
      Divider()
      Button("Remove…", role: .destructive) { removing = host }
    }
  }

  private func card(_ found: FoundHost) -> some View {
    HostCard(name: found.name, address: found.address.display, status: "Not paired", lit: true, locked: true, busy: false) {
      pairing = SavedHost(name: found.name, address: found.address)
    }
    .disabled(stream != nil)
  }

  private func open(_ host: SavedHost) {
    guard stream == nil else { return }
    guard let fingerprint = host.fingerprint, let secret = Keychain.secret(for: host.id) else { return pairing = host }
    connecting = host.id
    let settings = StreamSettings(HostStore.defaults)
    stream = StreamController(host: host, fingerprint: fingerprint, secret: secret, settings: settings, onStarted: { connecting = nil }) { failure in
      stream = nil
      connecting = nil
      problem =
        switch failure {
        case nil: nil
        case .unpaired:
          Problem(host: host, title: "“\(host.name)” doesn't know this Mac", text: "This Mac may have been removed in the host's dashboard.", pairAgain: true)
        case .changed:
          Problem(
            host: host, title: "“\(host.name)” has a different certificate",
            text: "Someone may be intercepting the connection. Pair again only if you reinstalled skylight on the host.", pairAgain: true)
        case .message(let text): Problem(host: host, title: "“\(host.name)” disconnected", text: text, pairAgain: false)
        }
    }
  }

  private func paired(_ host: SavedHost) {
    #if DEBUG
      if HostStore.testing { open(host) }
    #endif
  }

  /// Lets a test run pair or connect without clicks.
  private func startTest() {
    #if DEBUG
      guard HostStore.testing, let address = HostAddress(ProcessInfo.processInfo.environment["SKYLIGHT_TEST_HOST"] ?? "") else { return }
      if let known = store.hosts.first(where: { $0.address == address }) { open(known) } else { pairing = SavedHost(name: address.host, address: address) }
    #endif
  }
}

/// One host on the home page.
private struct HostCard: View {
  let name: String
  let address: String
  let status: String
  let lit: Bool
  let locked: Bool
  let busy: Bool
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      VStack(alignment: .leading, spacing: 14) {
        HStack(alignment: .top) {
          Image(systemName: "desktopcomputer").font(.system(size: 34, weight: .light)).symbolRenderingMode(.hierarchical)
          Spacer()
          if busy { ProgressView().controlSize(.small) } else if locked { Image(systemName: "lock.fill").foregroundStyle(.secondary) }
        }
        VStack(alignment: .leading, spacing: 3) {
          Text(name).font(.title3.weight(.semibold)).lineLimit(1)
          Text(address).font(.callout).opacity(0.75).lineLimit(1).truncationMode(.middle)
        }
        HStack(spacing: 6) {
          Circle().fill(lit ? AnyShapeStyle(.green) : AnyShapeStyle(.tertiary)).frame(width: 8, height: 8)
          Text(status).font(.caption).opacity(0.75)
        }
      }
      .padding(18)
      .frame(maxWidth: .infinity, alignment: .leading)
      .contentShape(.rect(cornerRadius: 22))
    }
    .buttonStyle(.plain)
    .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 22))
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("\(name), \(status)")
    .accessibilityHint(locked ? "Pairs with this host" : "Connects to this host")
    .accessibilityAddTraits(.isButton)
    .accessibilityAction(.default, action)
  }
}

/// Asks for the address of a host that does not show up by itself.
private struct AddHostView: View {
  let onAdd: (HostAddress) -> Void
  @Environment(\.dismiss) private var dismiss
  @State private var text = ""

  var body: some View {
    VStack(alignment: .leading, spacing: 16) {
      Text("Add Host").font(.title2.bold())
      TextField("Address", text: $text, prompt: Text("192.168.0.2 or pc.local")).textFieldStyle(.roundedBorder).controlSize(.large).onSubmit(add)
      HStack {
        Spacer()
        Button("Cancel", role: .cancel) { dismiss() }.buttonStyle(.glass).keyboardShortcut(.cancelAction)
        Button("Continue", action: add).buttonStyle(.glassProminent).keyboardShortcut(.defaultAction).disabled(HostAddress(text) == nil)
      }
      .controlSize(.large)
    }
    .padding(24)
    .frame(width: 380)
  }

  private func add() {
    guard let address = HostAddress(text) else { return }
    dismiss()
    onAdd(address)
  }
}

/// Pairs with a host by the code that it shows.
private struct PairView: View {
  private static let length = 6

  let host: SavedHost
  let store: HostStore
  let onPaired: (SavedHost) -> Void
  @Environment(\.dismiss) private var dismiss
  @FocusState private var focused: Bool
  @State private var client: PairingClient  // remembers the certificate between the two steps
  @State private var code = ""
  @State private var problem: String?
  @State private var shown = false  // the host shows a code
  @State private var busy = false

  init(host: SavedHost, store: HostStore, onPaired: @escaping (SavedHost) -> Void) {
    self.host = host
    self.store = store
    self.onPaired = onPaired
    _client = State(initialValue: PairingClient(address: host.address))
  }

  var body: some View {
    VStack(spacing: 20) {
      Text("Pair with “\(host.name)”").font(.title2.bold()).lineLimit(1)
      if shown {
        Text("Enter the code shown on “\(host.name)”").multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
        TextField("Pairing code", text: $code, prompt: Text("000000"))
          .textFieldStyle(.plain).font(.system(size: 30, weight: .semibold, design: .rounded)).monospacedDigit().tracking(6).multilineTextAlignment(.center)
          .focused($focused).disabled(busy)
          .frame(width: 210, height: 56).glassEffect(.regular, in: .rect(cornerRadius: 14))
          .onChange(of: code) {
            let digits = String(code.filter { $0.isASCII && $0.isNumber }.prefix(Self.length))
            if digits != code { code = digits } else if digits.count == Self.length { Task { await pair() } }
          }
      }
      if let problem {
        Label(problem, systemImage: "exclamationmark.triangle.fill").symbolRenderingMode(.multicolor).fixedSize(horizontal: false, vertical: true)
      } else if !shown {
        ProgressView("Contacting the host…").padding(.vertical, 24)
      }
      HStack {
        Button("Cancel", role: .cancel) { dismiss() }.buttonStyle(.glass).keyboardShortcut(.cancelAction)
        Button("New Code") { Task { await ask() } }.buttonStyle(.glass).disabled(busy)
        if shown {
          Button("Pair") { Task { await pair() } }.buttonStyle(.glassProminent).keyboardShortcut(.defaultAction)
            .disabled(busy || code.count != Self.length)
        }
      }
      .controlSize(.large)
    }
    .padding(28)
    .frame(width: 440)
    .task { await ask() }
  }

  /// Make the host show a code.
  private func ask() async {
    await work {
      code = ""
      try await client.showCode()
      shown = true
      #if DEBUG
        // A test run finds the code in a file, once the host has it.
        if HostStore.testing, let path = ProcessInfo.processInfo.environment["SKYLIGHT_TEST_CODE"] {
          try await Task.sleep(for: .seconds(2))
          code = try String(contentsOfFile: path, encoding: .utf8)
        }
      #endif
    }
    focused = shown
  }

  private func pair() async {
    await work {
      do {
        let result = try await client.pair(code: code)
        var host = host
        if let name = result.name, !name.isEmpty, host.name == host.address.host { host.name = name }
        guard let saved = store.save(host, paired: result) else {
          throw PairingClient.Problem("The Mac's keychain did not save the pairing. Unlock it and try again.")
        }
        dismiss()
        onPaired(saved)
      } catch {
        code = ""
        throw error
      }
    }
    focused = true
  }

  private func work(_ step: () async throws -> Void) async {
    guard !busy else { return }
    busy = true
    problem = nil
    do { try await step() } catch { if !Task.isCancelled { problem = explain(error) } }
    busy = false
  }
}

/// Soft sky behind the glass.
private struct Sky: View {
  @Environment(\.colorScheme) private var scheme

  var body: some View {
    let colors: [Color] =
      scheme == .dark
      ? [
        Color(red: 0.04, green: 0.07, blue: 0.18), Color(red: 0.06, green: 0.11, blue: 0.27), Color(red: 0.07, green: 0.10, blue: 0.24),
        Color(red: 0.08, green: 0.17, blue: 0.36), Color(red: 0.12, green: 0.25, blue: 0.46), Color(red: 0.16, green: 0.20, blue: 0.40),
        Color(red: 0.13, green: 0.24, blue: 0.42), Color(red: 0.33, green: 0.27, blue: 0.42), Color(red: 0.42, green: 0.28, blue: 0.34),
      ]
      : [
        Color(red: 0.55, green: 0.76, blue: 0.96), Color(red: 0.63, green: 0.82, blue: 0.98), Color(red: 0.60, green: 0.78, blue: 0.97),
        Color(red: 0.74, green: 0.88, blue: 0.99), Color(red: 0.84, green: 0.93, blue: 1.00), Color(red: 0.82, green: 0.88, blue: 0.98),
        Color(red: 0.92, green: 0.93, blue: 0.97), Color(red: 1.00, green: 0.91, blue: 0.85), Color(red: 1.00, green: 0.86, blue: 0.79),
      ]
    MeshGradient(width: 3, height: 3, points: [[0, 0], [0.5, 0], [1, 0], [0, 0.5], [0.6, 0.45], [1, 0.5], [0, 1], [0.5, 1], [1, 1]], colors: colors)
      .ignoresSafeArea()
  }
}
