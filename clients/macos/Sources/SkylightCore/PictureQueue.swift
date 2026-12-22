/// Pictures waiting for the screen: normally only the newest.
///
/// When pictures arrive just as they are due, jitter would make some miss their refresh and the next ones replace them.
/// So after a miss one picture is kept in reserve, until pictures have arrived with time to spare for a second.
public struct PictureQueue<Picture> {
  private var waiting: [(picture: Picture, arrived: Double)] = []
  private var spareSince: Double?

  public init() {}

  public var isEmpty: Bool { waiting.isEmpty }

  public mutating func add(_ picture: Picture, at time: Double) {
    waiting.append((picture, time))
    if waiting.count > 2 { waiting.removeFirst() }
  }

  /// The picture to draw now.
  public mutating func take(at time: Double) -> Picture? {
    guard let newest = waiting.last else { return nil }
    if waiting.count == 2, time - newest.arrived > 0.003 {
      let since = spareSince ?? time
      spareSince = since
      if time - since > 1 {
        spareSince = nil
        waiting.removeAll()
        return newest.picture
      }
    } else {
      spareSince = nil
    }
    return waiting.removeFirst().picture
  }

  public mutating func removeAll() { waiting.removeAll() }
}
