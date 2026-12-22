import XCTest

@testable import SkylightCore

final class PairingTests: XCTestCase {
  func testCheckDigitsMatchTheHost() {
    // The same values are in tests/unit/browser/test_pairing.cpp.
    func same(_ letter: String) -> String { String(repeating: letter, count: 64) }
    let code = PairingCode(fingerprint: same("A"), clientNonce: same("B"), hostNonce: same("C"), proof: "0427")
    XCTAssertEqual(code.check, "2133")
    XCTAssertEqual(code.proof, "0427")
    XCTAssertEqual(PairingCode.sha256(Data("abc".utf8)), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD")
  }

  func testRandomParts() {
    XCTAssertTrue(PairingCode.isHex256(PairingCode.randomNonce()))
    XCTAssertNotEqual(PairingCode.randomNonce(), PairingCode.randomNonce())
    XCTAssertEqual(PairingCode.randomProof().count, 4)
    XCTAssertFalse(PairingCode.isHex256("abc"))
  }

  func testHostsSurviveSaving() throws {
    let hosts = [SavedHost(name: "PC", address: HostAddress("pc.local")!, fingerprint: "AB"), SavedHost(name: "Other", address: HostAddress("[fd00::1]:5000")!)]
    XCTAssertEqual(try JSONDecoder().decode([SavedHost].self, from: JSONEncoder().encode(hosts)), hosts)
  }

  func testRecognizesASavedHostByAnyAddress() {
    let found = FoundHost(name: "PC", address: HostAddress("pc.local")!, numeric: ["192.168.0.2"])
    XCTAssertTrue(found.matches(HostAddress("PC.local")!))
    XCTAssertTrue(found.matches(HostAddress("192.168.0.2")!))
    XCTAssertFalse(found.matches(HostAddress("192.168.0.3")!))
    XCTAssertFalse(found.matches(HostAddress("192.168.0.2:5000")!))
  }

  func testShowsThePortOnlyWhenItIsUnusual() {
    XCTAssertEqual(HostAddress("https://pc.local:47990/pin")!.display, "pc.local")
    XCTAssertEqual(HostAddress("pc.local:5000")!.display, "pc.local:5000")
  }
}
