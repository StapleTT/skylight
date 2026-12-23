import XCTest

@testable import SkylightCore

final class SavedHostTests: XCTestCase {
  func testHostsSavedBeforeTheQualitySettingStillLoad() throws {
    let host = SavedHost(name: "pc", address: HostAddress("pc.local")!, fingerprint: "ab")
    var json = try JSONSerialization.jsonObject(with: JSONEncoder().encode(host)) as! [String: Any]
    XCTAssertNil(json["bitrateKbps"])
    XCTAssertEqual(try JSONDecoder().decode(SavedHost.self, from: JSONSerialization.data(withJSONObject: json)), host)
    json["bitrateKbps"] = 8000
    XCTAssertEqual(try JSONDecoder().decode(SavedHost.self, from: JSONSerialization.data(withJSONObject: json)).bitrateKbps, 8000)
  }
}
