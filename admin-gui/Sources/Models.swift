import Foundation

struct ServerCounts: Codable {
    var users: Int64 = 0
    var moments: Int64 = 0
    var diaries: Int64 = 0
    var albums: Int64 = 0
}

struct ChromiumStatus: Codable {
    var running: Bool = false
    var port: Int = 0
    var needs_login: Bool = false
    var status: String = "未运行"
    var url: String = ""
}

struct StatusResponse: Codable {
    var ok: Bool
    var pid: Int = 0
    var uptime_secs: Int64 = 0
    var bind_addr: String = ""
    var root_dir: String = ""
    var qzone_enabled: Bool = false
    var sanctuary_db_size: Int64 = 0
    var content_db_size: Int64 = 0
    var counts: ServerCounts = ServerCounts()
    var chromium: ChromiumStatus = ChromiumStatus()
}

struct AppSetting: Codable {
    var owner_username: String = ""
    var owner_secret: String = ""
    var supabase_url: String = ""
    var supabase_publishable_key: String = ""
    var x_username: String = ""
    var x_bearer_token: String = ""
    var x_rss_url: String = ""
    var x_max_results: Int = -1
    var x_since_date: String = "19800101"
    var qq_number: String = ""
    var qq_password: String = ""
    var qzone_chromium_path: String = ""
    var qzone_base_url: String = "https://user.qzone.qq.com"
    var qzone_moments_max: Int = -1
    var qzone_diaries_max: Int = -1
    var qzone_albums_max: Int = -1
    var qzone_since_date: String = "19800101"
    var qzone_media_album_name: String = "说说和日志相册"
}

struct SocialLink: Codable, Identifiable {
    var id = UUID()
    var name: String = ""
    var url: String = ""

    enum CodingKeys: String, CodingKey {
        case name, url
    }
}

struct ZoneSetting: Codable {
    var blog_name: String = ""
    var nickname: String = ""
    var avatar: String = ""
    var badge: String = ""
    var bio: String = ""
    var intro_md: String = ""
    var moment_card_style: String = "rain"
    var socials: [SocialLink] = []
}

struct SettingsResponse: Codable {
    var ok: Bool
    var app_setting: AppSetting?
    var zone_setting: ZoneSetting?
}

struct LogEntry: Codable, Identifiable, Equatable {
    var id: UInt64
    var ts: Int64
    var time_str: String
    var level: String
    var message: String
}

struct FileEntry: Codable, Identifiable, Equatable {
    var id: String { path }
    var name: String
    var path: String
    var is_dir: Bool
    var size: Int64
    var modified_ts: Int64
    var kind: String
}

struct FileListResponse: Codable {
    var ok: Bool
    var path: String = ""
    var entries: [FileEntry] = []
    var error: String?
}

struct FileReadResponse: Codable {
    var ok: Bool
    var path: String = ""
    var content: String = ""
    var size: Int64 = 0
    var error: String?
}

struct SimpleResponse: Codable {
    var ok: Bool
    var message: String?
    var error: String?
    var port: Int?
    var stopped: Bool?
    var needs_restart: Bool?
}

enum AdminTab: String, CaseIterable, Identifiable {
    case overview = "overview"
    case settings = "settings"
    case logs = "logs"
    case files = "files"
    case chromium = "chromium"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .overview: return "概览与状态"
        case .settings: return "服务器配置"
        case .logs: return "命令行输出"
        case .files: return "文件管理"
        case .chromium: return "内置浏览器"
        }
    }

    var shortTitle: String {
        switch self {
        case .overview: return "概览"
        case .settings: return "配置"
        case .logs: return "日志"
        case .files: return "文件"
        case .chromium: return "浏览器"
        }
    }

    var icon: String {
        switch self {
        case .overview: return "square.grid.2x2.fill"
        case .settings: return "slider.horizontal.3"
        case .logs: return "terminal.fill"
        case .files: return "folder.fill"
        case .chromium: return "globe"
        }
    }
}
