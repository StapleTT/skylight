import XCTest

@testable import SkylightCore

/// Runs against Tests/host, which has the same network library as the real host. Without it, these tests are skipped.
final class TransportTests: XCTestCase {
  private var host: Process!
  private var output: FileHandle!
  private var port = 0
  private var fingerprint: [UInt8] = []

  override func setUpWithError() throws {
    continueAfterFailure = false  // everything after it would only wait
    guard let path = ProcessInfo.processInfo.environment["SKYLIGHT_TEST_HOST_PROGRAM"] else { throw XCTSkip("SKYLIGHT_TEST_HOST_PROGRAM is not set") }
    host = Process()
    host.executableURL = URL(fileURLWithPath: path)
    let pipe = Pipe()
    host.standardOutput = pipe
    try host.run()
    output = pipe.fileHandleForReading
    let start = readLine().split(separator: " ")
    port = try XCTUnwrap(Int(start.first ?? ""))
    let hash = Array(try XCTUnwrap(start.last))
    fingerprint = stride(from: 0, to: hash.count, by: 2).compactMap { UInt8(String(hash[$0...$0 + 1]), radix: 16) }
    XCTAssertEqual(fingerprint.count, 32)
  }

  override func tearDown() {
    host?.terminate()
    host?.waitUntilExit()
  }

  private func readLine() -> String {
    var line = Data()
    while let byte = try? output.read(upToCount: 1), byte != Data([10]), !byte.isEmpty { line += byte }
    return String(decoding: line, as: UTF8.self)
  }

  private func connect(_ fingerprint: [UInt8]) -> Transport {
    Transport(host: "127.0.0.1", port: port, fingerprint: fingerprint, hello: "secret\nopen here\n", queue: DispatchQueue(label: "test", qos: .userInteractive))
  }

  func testCarriesLinesAndMessages() {
    let transport = connect(fingerprint)
    let greeted = expectation(description: "hello"), answered = expectation(description: "ping"), long = expectation(description: "long line")
    let all = expectation(description: "more streams than allowed at once"), large = expectation(description: "large"), whole = expectation(description: "after a reset")
    let text = String(repeating: "é", count: 300_000)
    var lines: [String] = []
    var numbers: Set<UInt32> = []
    transport.onLine = { line in
      lines.append(line)
      switch line {
      case "heard open here": greeted.fulfill()
      case "pong 1.5": answered.fulfill()
      case "heard clipboard " + text: long.fulfill()
      default: break
      }
    }
    transport.onMessage = { content in
      if content.count == 4 {
        numbers.insert(content.reversed().reduce(0) { $0 << 8 | UInt32($1) })
        if numbers.count == 3000 { all.fulfill() }
      } else if content.count == 3_000_000 {
        XCTAssertTrue(content.allSatisfy { $0 == 7 })
        large.fulfill()
      } else {
        XCTAssertEqual(String(decoding: content, as: UTF8.self), "whole")  // never a part of the one that was given up
        whole.fulfill()
      }
    }
    transport.onEnd = { XCTFail("ended: \(String(describing: $0))") }
    XCTAssertFalse(transport.send("too early"))
    transport.start()
    wait(for: [greeted], timeout: 10)
    XCTAssertEqual(lines.first, "heard secret")
    transport.send("ping 1.5")
    transport.send("clipboard " + text)
    wait(for: [answered, long], timeout: 10, enforceOrder: true)
    transport.send("many 3000")
    wait(for: [all], timeout: 30)
    transport.send("large 3000000")
    wait(for: [large], timeout: 10)
    transport.send("reset")
    wait(for: [whole], timeout: 10)

    let closed = expectation(description: "closed")
    let start = Date()
    transport.close { closed.fulfill() }
    wait(for: [closed], timeout: 5)
    XCTAssertTrue(readLine().hasPrefix("/stream ended: "))
    XCTAssertLessThan(Date().timeIntervalSince(start), 2, "the host has to notice at once")
    XCTAssertFalse(transport.send("too late"))
  }

  func testTellsWhenTheHostEndsIt() {
    let transport = connect(fingerprint)
    let ended = expectation(description: "end"), said = expectation(description: "last words")
    transport.onLine = { line in
      if line == "heard open here" { transport.send("bye") }
      if line == "bye now" { said.fulfill() }
    }
    transport.onEnd = { _ in ended.fulfill() }
    transport.start()
    wait(for: [said, ended], timeout: 10, enforceOrder: true)
  }

  func testRefusesAnotherCertificate() {
    let transport = connect([UInt8](repeating: 0, count: 32))
    let ended = expectation(description: "refused")
    transport.onLine = { _ in XCTFail("talked to an impostor") }
    transport.onEnd = { _ in ended.fulfill() }
    transport.start()
    wait(for: [ended], timeout: 10)
  }
}
