import Foundation
import AppKit
import Combine

@MainActor
final class AdminClient: ObservableObject {
    @Published var serverURL: String = UserDefaults.standard.string(forKey: "sanctuary_admin_url") ?? ("https" + "://127.0.0.1:30087")
    @Published var ownerSecret: String = ""
    @Published var isAuthenticated: Bool = false
    @Published var isConnecting: Bool = false
    @Published var connectionError: String? = nil

    @Published var status: StatusResponse? = nil
    @Published var appSetting: AppSetting = AppSetting()
    @Published var zoneSetting: ZoneSetting = ZoneSetting()

    @Published var logs: [LogEntry] = []
    @Published var currentDir: String = ""
    @Published var files: [FileEntry] = []

    @Published var chromiumStatus: ChromiumStatus = ChromiumStatus()
    @Published var chromiumFrame: NSImage? = nil
    @Published var chromiumURL: String = ""
    @Published var chromiumTitle: String = ""

    @Published var toastMessage: String? = nil

    private var statusTimer: Timer?
    private var logsTask: URLSessionWebSocketTask?
    private var chromiumTask: URLSessionWebSocketTask?
    private var session: URLSession
    private var toastTask: Task<Void, Never>?

    init() {
        let cfg = URLSessionConfiguration.default
        cfg.timeoutIntervalForRequest = 15
        self.session = URLSession(configuration: cfg)
        self.ownerSecret = Self.autoLoadSecret()
    }

    static func autoLoadSecret() -> String {
        let candidates = [
            URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("setting.json"),
            Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("setting.json"),
            Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("setting.json"),
        ]
        for url in candidates {
            if let data = try? Data(contentsOf: url),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let sec = obj["owner_secret"] as? String, !sec.trimmingCharacters(in: .whitespaces).isEmpty {
                return sec
            }
        }
        return ""
    }

    func showToast(_ msg: String) {
        toastMessage = msg
        toastTask?.cancel()
        toastTask = Task {
            try? await Task.sleep(nanoseconds: 2_800_000_000)
            if !Task.isCancelled {
                self.toastMessage = nil
            }
        }
    }

    private func normalizedBase() -> String {
        var s = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
        while s.hasSuffix("/") { s.removeLast() }
        if !s.contains("://") {
            s = "https" + "://" + s
        }
        return s
    }

    private func makeRequest(_ path: String, method: String = "GET", body: Data? = nil, contentType: String? = "application/json") -> URLRequest? {
        guard let url = URL(string: normalizedBase() + path) else { return nil }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue(ownerSecret.trimmingCharacters(in: .whitespacesAndNewlines), forHTTPHeaderField: "X-Owner-Secret")
        if let body = body {
            req.httpBody = body
            if let ct = contentType {
                req.setValue(ct, forHTTPHeaderField: "Content-Type")
            }
        }
        return req
    }

    private func makeWSURL(_ path: String) -> URL? {
        var comps = URLComponents(string: normalizedBase() + path)
        if comps?.scheme == "https" {
            comps?.scheme = "wss"
        } else {
            comps?.scheme = "ws"
        }
        return comps?.url
    }

    func connect() async {
        isConnecting = true
        connectionError = nil
        UserDefaults.standard.set(normalizedBase(), forKey: "sanctuary_admin_url")

        guard let req = makeRequest("/api/admin/status") else {
            connectionError = "服务器地址格式无效"
            isConnecting = false
            return
        }
        do {
            let (data, resp) = try await session.data(for: req)
            let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if code == 401 || code == 403 {
                connectionError = "管理密钥（owner_secret）验证失败"
                isAuthenticated = false
                isConnecting = false
                return
            }
            guard code == 200 else {
                connectionError = "连接失败，HTTP 状态码：\(code)"
                isAuthenticated = false
                isConnecting = false
                return
            }
            let decoded = try JSONDecoder().decode(StatusResponse.self, from: data)
            self.status = decoded
            self.chromiumStatus = decoded.chromium
            self.isAuthenticated = true
            self.isConnecting = false
            startPolling()
            connectLogsWS()
            await loadSettings()
            await loadDir("")
        } catch {
            connectionError = "无法连接到服务端：\(error.localizedDescription)\n请确认 sanctuary-core 正在运行"
            isAuthenticated = false
            isConnecting = false
        }
    }

    func disconnect() {
        statusTimer?.invalidate()
        statusTimer = nil
        logsTask?.cancel(with: .goingAway, reason: nil)
        logsTask = nil
        chromiumTask?.cancel(with: .goingAway, reason: nil)
        chromiumTask = nil
        isAuthenticated = false
    }

    private func startPolling() {
        statusTimer?.invalidate()
        statusTimer = Timer.scheduledTimer(withTimeInterval: 3.0, repeats: true) { [weak self] _ in
            Task { @MainActor in
                await self?.refreshStatus()
            }
        }
    }

    func refreshStatus() async {
        guard isAuthenticated, let req = makeRequest("/api/admin/status") else { return }
        if let (data, resp) = try? await session.data(for: req),
           (resp as? HTTPURLResponse)?.statusCode == 200,
           let decoded = try? JSONDecoder().decode(StatusResponse.self, from: data) {
            self.status = decoded
            self.chromiumStatus = decoded.chromium
            if !decoded.chromium.url.isEmpty && chromiumURL.isEmpty {
                chromiumURL = decoded.chromium.url
            }
        }
    }

    // MARK: - Settings
    func loadSettings() async {
        guard let req = makeRequest("/api/admin/settings") else { return }
        do {
            let (data, resp) = try await session.data(for: req)
            guard (resp as? HTTPURLResponse)?.statusCode == 200 else { return }
            let decoded = try JSONDecoder().decode(SettingsResponse.self, from: data)
            if let a = decoded.app_setting { self.appSetting = a }
            if let z = decoded.zone_setting { self.zoneSetting = z }
        } catch {
            showToast("读取配置失败：\(error.localizedDescription)")
        }
    }

    func saveAppSettings() async {
        guard let body = try? JSONEncoder().encode(appSetting),
              let req = makeRequest("/api/admin/settings/app", method: "PUT", body: body) else { return }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(SimpleResponse.self, from: data)
            showToast(res.ok ? (res.message ?? "setting.json 已保存") : (res.error ?? "保存失败"))
        } catch {
            showToast("保存失败：\(error.localizedDescription)")
        }
    }

    func saveZoneSettings() async {
        guard let body = try? JSONEncoder().encode(zoneSetting),
              let req = makeRequest("/api/admin/settings/zone", method: "PUT", body: body) else { return }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(SimpleResponse.self, from: data)
            showToast(res.ok ? (res.message ?? "zone_setting.toml 已保存") : (res.error ?? "保存失败"))
        } catch {
            showToast("保存失败：\(error.localizedDescription)")
        }
    }

    // MARK: - Sync
    func triggerSync(kind: String) async {
        guard let req = makeRequest("/api/admin/sync/\(kind)", method: "POST") else { return }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(SimpleResponse.self, from: data)
            showToast(res.message ?? res.error ?? "操作已发送")
            await refreshStatus()
        } catch {
            showToast("触发同步失败：\(error.localizedDescription)")
        }
    }

    // MARK: - Logs WebSocket
    func connectLogsWS() {
        logsTask?.cancel(with: .goingAway, reason: nil)
        guard isAuthenticated, let url = makeWSURL("/api/admin/logs/ws") else { return }
        var req = URLRequest(url: url)
        req.setValue(ownerSecret.trimmingCharacters(in: .whitespacesAndNewlines), forHTTPHeaderField: "X-Owner-Secret")
        let task = session.webSocketTask(with: req)
        self.logsTask = task
        task.resume()
        receiveNextLog(task)
    }

    private func receiveNextLog(_ task: URLSessionWebSocketTask) {
        task.receive { [weak self] result in
            Task { @MainActor in
                guard let self = self, self.logsTask === task else { return }
                switch result {
                case .success(let msg):
                    if case .string(let text) = msg, let data = text.data(using: .utf8) {
                        if let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                           let type = dict["type"] as? String {
                            if type == "backlog", let raw = dict["logs"],
                               let rawData = try? JSONSerialization.data(withJSONObject: raw),
                               let arr = try? JSONDecoder().decode([LogEntry].self, from: rawData) {
                                self.logs = arr
                            } else if type == "entry", let raw = dict["entry"],
                                      let rawData = try? JSONSerialization.data(withJSONObject: raw),
                                      let entry = try? JSONDecoder().decode(LogEntry.self, from: rawData) {
                                self.logs.append(entry)
                                if self.logs.count > 1000 { self.logs.removeFirst(self.logs.count - 1000) }
                            }
                        }
                    }
                    self.receiveNextLog(task)
                case .failure:
                    try? await Task.sleep(nanoseconds: 2_500_000_000)
                    if self.isAuthenticated && self.logsTask === task {
                        self.connectLogsWS()
                    }
                }
            }
        }
    }

    func clearLogs() async {
        guard let req = makeRequest("/api/admin/logs", method: "DELETE") else { return }
        _ = try? await session.data(for: req)
        logs.removeAll()
        showToast("已清空日志")
    }

    // MARK: - Files
    func loadDir(_ path: String) async {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
        guard let req = makeRequest("/api/admin/files?path=\(encoded)") else { return }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(FileListResponse.self, from: data)
            if res.ok {
                self.currentDir = res.path
                self.files = res.entries
            } else {
                showToast(res.error ?? "加载目录失败")
            }
        } catch {
            showToast("加载目录失败：\(error.localizedDescription)")
        }
    }

    func readFile(_ path: String) async -> String? {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
        guard let req = makeRequest("/api/admin/files/read?path=\(encoded)") else { return nil }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(FileReadResponse.self, from: data)
            if res.ok { return res.content }
            showToast(res.error ?? "读取失败")
        } catch {
            showToast("读取失败：\(error.localizedDescription)")
        }
        return nil
    }

    func writeFile(path: String, content: String) async -> Bool {
        let payload: [String: String] = ["path": path, "content": content]
        guard let body = try? JSONSerialization.data(withJSONObject: payload),
              let req = makeRequest("/api/admin/files/write", method: "PUT", body: body) else { return false }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(SimpleResponse.self, from: data)
            showToast(res.ok ? "文件已保存" : (res.error ?? "保存失败"))
            return res.ok
        } catch {
            showToast("保存失败：\(error.localizedDescription)")
            return false
        }
    }

    func mkdir(path: String) async -> Bool {
        guard let body = try? JSONSerialization.data(withJSONObject: ["path": path]),
              let req = makeRequest("/api/admin/files/mkdir", method: "POST", body: body) else { return false }
        if let (data, _) = try? await session.data(for: req),
           let res = try? JSONDecoder().decode(SimpleResponse.self, from: data) {
            showToast(res.ok ? "已创建文件夹" : (res.error ?? "创建失败"))
            if res.ok { await loadDir(currentDir) }
            return res.ok
        }
        return false
    }

    func rename(from: String, to: String) async -> Bool {
        guard let body = try? JSONSerialization.data(withJSONObject: ["from": from, "to": to]),
              let req = makeRequest("/api/admin/files/rename", method: "POST", body: body) else { return false }
        if let (data, _) = try? await session.data(for: req),
           let res = try? JSONDecoder().decode(SimpleResponse.self, from: data) {
            showToast(res.ok ? "已重命名" : (res.error ?? "重命名失败"))
            if res.ok { await loadDir(currentDir) }
            return res.ok
        }
        return false
    }

    func deleteFile(path: String) async -> Bool {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
        guard let req = makeRequest("/api/admin/files?path=\(encoded)", method: "DELETE") else { return false }
        if let (data, _) = try? await session.data(for: req),
           let res = try? JSONDecoder().decode(SimpleResponse.self, from: data) {
            showToast(res.ok ? "已删除" : (res.error ?? "删除失败"))
            if res.ok { await loadDir(currentDir) }
            return res.ok
        }
        return false
    }

    func fetchRawData(path: String) async -> Data? {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
        guard let req = makeRequest("/api/admin/files/raw?path=\(encoded)") else { return nil }
        if let (data, resp) = try? await session.data(for: req),
           (resp as? HTTPURLResponse)?.statusCode == 200 {
            return data
        }
        return nil
    }

    func rawVideoURL(path: String) -> URL? {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
        return URL(string: normalizedBase() + "/api/admin/files/raw?path=\(encoded)")
    }

    func uploadLocalFile(_ fileURL: URL) async {
        guard let fileData = try? Data(contentsOf: fileURL) else {
            showToast("无法读取本地文件")
            return
        }
        let boundary = "SanctuaryBoundary-\(UUID().uuidString)"
        let filename = fileURL.lastPathComponent
        var body = Data()
        body.append("--\(boundary)\r\n".data(using: .utf8)!)
        body.append("Content-Disposition: form-data; name=\"file\"; filename=\"\(filename)\"\r\n".data(using: .utf8)!)
        body.append("Content-Type: application/octet-stream\r\n\r\n".data(using: .utf8)!)
        body.append(fileData)
        body.append("\r\n--\(boundary)--\r\n".data(using: .utf8)!)

        let encoded = currentDir.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? ""
        guard let req = makeRequest("/api/admin/files/upload?path=\(encoded)", method: "POST", body: body, contentType: "multipart/form-data; boundary=\(boundary)") else { return }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(SimpleResponse.self, from: data)
            if res.ok {
                showToast("已上传 \(filename)")
                await loadDir(currentDir)
            } else {
                showToast(res.error ?? "上传失败")
            }
        } catch {
            showToast("上传失败：\(error.localizedDescription)")
        }
    }

    // MARK: - Embedded Headless Chromium WebSocket
    func connectChromiumWS() {
        guard chromiumTask == nil, isAuthenticated, let url = makeWSURL("/api/admin/chromium/ws") else { return }
        var req = URLRequest(url: url)
        req.setValue(ownerSecret.trimmingCharacters(in: .whitespacesAndNewlines), forHTTPHeaderField: "X-Owner-Secret")
        let task = session.webSocketTask(with: req)
        self.chromiumTask = task
        task.resume()
        receiveNextChromium(task)
    }

    func disconnectChromiumWS() {
        chromiumTask?.cancel(with: .goingAway, reason: nil)
        chromiumTask = nil
    }

    private func receiveNextChromium(_ task: URLSessionWebSocketTask) {
        task.receive { [weak self] result in
            Task { @MainActor in
                guard let self = self, self.chromiumTask === task else { return }
                switch result {
                case .success(let msg):
                    switch msg {
                    case .data(let bytes):
                        if let img = NSImage(data: bytes) {
                            self.chromiumFrame = img
                        }
                    case .string(let text):
                        if let data = text.data(using: .utf8),
                           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                           (obj["type"] as? String) == "meta" {
                            let running = (obj["running"] as? Bool) ?? false
                            let needsLogin = (obj["needs_login"] as? Bool) ?? false
                            let status = (obj["status"] as? String) ?? (running ? "运行中" : "未运行")
                            let port = (obj["port"] as? Int) ?? 0
                            let url = (obj["url"] as? String) ?? ""
                            let title = (obj["title"] as? String) ?? ""
                            self.chromiumStatus = ChromiumStatus(running: running, port: port, needs_login: needsLogin, status: status, url: url)
                            if !url.isEmpty { self.chromiumURL = url }
                            if !title.isEmpty { self.chromiumTitle = title }
                            if !running { self.chromiumFrame = nil }
                        }
                    @unknown default:
                        break
                    }
                    self.receiveNextChromium(task)
                case .failure:
                    self.chromiumTask = nil
                }
            }
        }
    }

    func sendChromiumCommand(_ payload: [String: Any]) {
        guard let task = chromiumTask,
              let data = try? JSONSerialization.data(withJSONObject: payload),
              let text = String(data: data, encoding: .utf8) else { return }
        task.send(.string(text)) { _ in }
    }

    func startChromium(url: String? = nil) async {
        var obj: [String: Any] = [:]
        if let u = url, !u.trimmingCharacters(in: .whitespaces).isEmpty {
            obj["url"] = u.trimmingCharacters(in: .whitespaces)
        }
        guard let body = try? JSONSerialization.data(withJSONObject: obj),
              let req = makeRequest("/api/admin/chromium/start", method: "POST", body: body) else { return }
        do {
            let (data, _) = try await session.data(for: req)
            let res = try JSONDecoder().decode(SimpleResponse.self, from: data)
            if res.ok {
                showToast("内置 Chromium 已启动 (CDP :\(res.port ?? 0))")
                await refreshStatus()
                connectChromiumWS()
            } else {
                showToast(res.error ?? "启动 Chromium 失败")
            }
        } catch {
            showToast("启动失败：\(error.localizedDescription)")
        }
    }

    func stopChromium() async {
        guard let req = makeRequest("/api/admin/chromium/stop", method: "POST") else { return }
        if let (data, _) = try? await session.data(for: req),
           let res = try? JSONDecoder().decode(SimpleResponse.self, from: data) {
            showToast((res.stopped ?? false) ? "已关闭手动浏览器" : "当前无手动启动的浏览器")
            await refreshStatus()
        }
    }
}
