import Foundation

/// The preset that loads by itself when audio moves to a device (D52).
enum DevicePresetModel: Codable, Equatable {
    case standard
    case saved(String)

    enum CodingKeys: String, CodingKey { case Saved }

    init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let str = try? single.decode(String.self), str == "Default" {
            self = .standard
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self = .saved(try container.decode(String.self, forKey: .Saved))
    }

    func encode(to encoder: Encoder) throws {
        switch self {
        case .standard:
            var c = encoder.singleValueContainer()
            try c.encode("Default")
        case .saved(let name):
            var c = encoder.container(keyedBy: CodingKeys.self)
            try c.encode(name, forKey: .Saved)
        }
    }

    var jsonValue: Any {
        switch self {
        case .standard: "Default"
        case .saved(let name): ["Saved": name]
        }
    }

    var title: String {
        switch self {
        case .standard: "Default"
        case .saved(let name): name
        }
    }
}

struct DeviceAssignmentModel: Codable, Equatable {
    let preset: DevicePresetModel
    let device_name: String
}
