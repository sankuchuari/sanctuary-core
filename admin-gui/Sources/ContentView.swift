import SwiftUI
import AppKit
import AVKit
import UniformTypeIdentifiers
import Combine

@MainActor
final class AdminUIState: ObservableObject {
    @Published var activeTab: AdminTab = .overview
    @Published var preferDark: Bool = true
    @Published var followSystem: Bool = false

    // Connect
    @Published var showConnectSecret: Bool = false

    // Settings
    @Published var settingsSubTab: Int = 0
    @Published var showPasswords: Bool = false

    // Logs
    @Published var levelFilter: String = "ALL"
    @Published var searchText: String = ""
    @Published var autoScroll: Bool = true

    // Files
    @Published var selectedEntry: FileEntry? = nil
    @Published var editorContent: String = ""
    @Published var previewImage: NSImage? = nil
    @Published var videoPlayer: AVPlayer? = nil
    @Published var isLoadingPreview: Bool = false
    @Published var showMkdirPrompt: Bool = false
    @Published var newFolderName: String = ""
    @Published var showRenamePrompt: Bool = false
    @Published var renameTarget: String = ""

    // Chromium
    @Published var urlInput: String = ""
    @Published var imeText: String = ""
}

struct ContentView: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var effectiveScheme: ColorScheme {
        ui.followSystem ? scheme : (ui.preferDark ? .dark : .light)
    }

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            if !client.isAuthenticated {
                ConnectView()
            } else {
                MainShellView()
            }

            if let toast = client.toastMessage {
                let p = M3Palette.current(effectiveScheme)
                Text(toast)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.onSurface)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 10)
                    .background(p.surfaceContainerHigh)
                    .clipShape(Capsule())
                    .overlay(Capsule().stroke(p.outlineVariant, lineWidth: 1))
                    .shadow(color: .black.opacity(0.25), radius: 12, y: 4)
                    .padding(20)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .preferredColorScheme(ui.followSystem ? nil : (ui.preferDark ? .dark : .light))
        .animation(.easeOut(duration: 0.18), value: client.toastMessage)
        .onAppear {
            if !client.ownerSecret.isEmpty {
                Task { await client.connect() }
            }
        }
    }
}

// MARK: - Connect / Unlock View (M3 Expressive Card)
struct ConnectView: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        ZStack {
            p.background.ignoresSafeArea()

            VStack(spacing: 20) {
                HStack(spacing: 12) {
                    Image(systemName: "server.rack")
                        .font(.system(size: 24, weight: .semibold))
                        .foregroundStyle(p.onPrimary)
                        .frame(width: 48, height: 48)
                        .background(p.primary)
                        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Sanctuary 服务端")
                            .font(.system(size: 22, weight: .bold))
                            .foregroundStyle(p.onSurface)
                        Text("原生桌面控制台 · Material 3")
                            .font(.system(size: 12.5))
                            .foregroundStyle(p.onSurfaceVariant)
                    }
                    Spacer()
                }

                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("服务端地址")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(p.onSurfaceVariant)
                        TextField("127.0.0.1:30087", text: $client.serverURL)
                            .textFieldStyle(M3TextFieldStyle())
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("管理密钥 (owner_secret)")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(p.onSurfaceVariant)
                        HStack(spacing: 8) {
                            Group {
                                if ui.showConnectSecret {
                                    TextField("输入 setting.json 中的密钥", text: $client.ownerSecret)
                                } else {
                                    SecureField("输入 setting.json 中的密钥", text: $client.ownerSecret)
                                }
                            }
                            .textFieldStyle(M3TextFieldStyle())
                            .onSubmit { Task { await client.connect() } }

                            Button(ui.showConnectSecret ? "隐藏" : "显示") { ui.showConnectSecret.toggle() }
                                .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                        }
                    }

                    if let err = client.connectionError {
                        Text(err)
                            .font(.system(size: 12.5))
                            .foregroundStyle(p.error)
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(p.errorContainer.opacity(0.6))
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }

                    HStack {
                        Button {
                            ui.followSystem = false
                            ui.preferDark.toggle()
                        } label: {
                            Label(ui.preferDark ? "浅色" : "深色", systemImage: ui.preferDark ? "sun.max.fill" : "moon.fill")
                        }
                        .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))

                        Spacer()

                        Button {
                            Task { await client.connect() }
                        } label: {
                            if client.isConnecting {
                                ProgressView().controlSize(.small).padding(.horizontal, 12)
                            } else {
                                Text("连接控制台")
                            }
                        }
                        .buttonStyle(M3ButtonStyle(variant: .filled))
                        .disabled(client.isConnecting || client.ownerSecret.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                    .padding(.top, 4)
                }
            }
            .padding(28)
            .frame(width: 440)
            .background(p.surfaceContainer)
            .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 28, style: .continuous)
                    .stroke(p.outlineVariant.opacity(0.7), lineWidth: 1)
            )
            .shadow(color: .black.opacity(scheme == .dark ? 0.4 : 0.08), radius: 28, y: 12)
        }
    }
}

// MARK: - Main Shell with M3 Navigation Rail
struct MainShellView: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        HStack(spacing: 0) {
            // M3 Navigation Rail
            VStack(spacing: 6) {
                VStack(spacing: 6) {
                    Circle()
                        .fill(p.ok)
                        .frame(width: 10, height: 10)
                        .shadow(color: p.ok.opacity(0.6), radius: 6)
                    Text("Sanctuary")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(p.onSurface)
                }
                .padding(.top, 16)
                .padding(.bottom, 14)

                ForEach(AdminTab.allCases) { tab in
                    M3RailItem(
                        tab: tab,
                        selected: ui.activeTab == tab,
                        badge: badgeText(for: tab),
                        badgeWarn: tab == .chromium && client.chromiumStatus.needs_login
                    ) {
                        ui.activeTab = tab
                        if tab == .settings {
                            Task { await client.loadSettings() }
                        } else if tab == .files {
                            Task { await client.loadDir(client.currentDir) }
                        } else if tab == .chromium {
                            client.connectChromiumWS()
                        }
                    }
                }

                Spacer()

                Button {
                    ui.followSystem = false
                    ui.preferDark.toggle()
                } label: {
                    Image(systemName: ui.preferDark ? "sun.max.fill" : "moon.fill")
                        .font(.system(size: 15))
                        .foregroundStyle(p.onSurfaceVariant)
                        .frame(width: 40, height: 40)
                        .background(p.surfaceContainerHigh.opacity(0.7))
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
                .help("切换深浅色主题")

                Button {
                    client.disconnect()
                } label: {
                    Image(systemName: "lock.fill")
                        .font(.system(size: 14))
                        .foregroundStyle(p.onSurfaceVariant)
                        .frame(width: 40, height: 40)
                        .background(p.surfaceContainerHigh.opacity(0.7))
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
                .help("断开并锁定后台")
                .padding(.bottom, 16)
            }
            .frame(width: 84)
            .background(p.surface)
            .overlay(alignment: .trailing) {
                Rectangle().fill(p.outlineVariant.opacity(0.45)).frame(width: 1)
            }

            // Content Area
            VStack(spacing: 0) {
                // M3 Top App Bar
                HStack(spacing: 12) {
                    Text(ui.activeTab.title)
                        .font(.system(size: 20, weight: .bold))
                        .foregroundStyle(p.onSurface)

                    Spacer()

                    Button("同步 QQ 空间") {
                        Task { await client.triggerSync(kind: "qzone") }
                    }
                    .buttonStyle(M3ButtonStyle(variant: .tonal, compact: true))

                    Button("同步 X") {
                        Task { await client.triggerSync(kind: "x") }
                    }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))

                    Button {
                        Task { await client.refreshStatus() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                }
                .padding(.horizontal, 22)
                .frame(height: 60)
                .background(p.surface.opacity(0.85))
                .overlay(alignment: .bottom) {
                    Rectangle().fill(p.outlineVariant.opacity(0.4)).frame(height: 1)
                }

                // Alert Banner if Chromium needs login/captcha verification
                if client.chromiumStatus.needs_login {
                    HStack {
                        Image(systemName: "exclamationmark.triangle.fill")
                        Text("QQ 空间同步需要完成扫码或验证码验证（已内嵌在本桌面端，不再单独弹出窗口）")
                            .font(.system(size: 13, weight: .medium))
                        Spacer()
                        Button("立即前往验证") {
                            ui.activeTab = .chromium
                            client.connectChromiumWS()
                        }
                        .buttonStyle(M3ButtonStyle(variant: .filled, compact: true))
                    }
                    .foregroundStyle(p.warn)
                    .padding(.horizontal, 18)
                    .padding(.vertical, 10)
                    .background(p.warn.opacity(0.14))
                    .overlay(alignment: .bottom) {
                        Rectangle().fill(p.warn.opacity(0.35)).frame(height: 1)
                    }
                }

                // Active Tab Body
                Group {
                    switch ui.activeTab {
                    case .overview: OverviewTab()
                    case .settings: SettingsTab()
                    case .logs: LogsTab()
                    case .files: FilesTab()
                    case .chromium: ChromiumTab()
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(20)
                .background(p.background)
            }
        }
    }

    private func badgeText(for tab: AdminTab) -> String? {
        switch tab {
        case .logs:
            return client.logs.isEmpty ? nil : "\(client.logs.count)"
        case .chromium:
            if client.chromiumStatus.needs_login { return "验证" }
            return client.chromiumStatus.running ? "ON" : nil
        default:
            return nil
        }
    }
}

struct M3RailItem: View {
    let tab: AdminTab
    let selected: Bool
    let badge: String?
    let badgeWarn: Bool
    let action: () -> Void
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        Button(action: action) {
            VStack(spacing: 4) {
                ZStack(alignment: .topTrailing) {
                    Image(systemName: tab.icon)
                        .font(.system(size: 17, weight: selected ? .semibold : .regular))
                        .foregroundStyle(selected ? p.onSecondaryContainer : p.onSurfaceVariant)
                        .frame(width: 56, height: 32)
                        .background(selected ? p.secondaryContainer : Color.clear)
                        .clipShape(Capsule())

                    if let b = badge {
                        Text(b)
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(badgeWarn ? p.onError : p.onPrimary)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1)
                            .background(badgeWarn ? p.warn : p.primary)
                            .clipShape(Capsule())
                            .offset(x: 4, y: -4)
                    }
                }
                Text(tab.shortTitle)
                    .font(.system(size: 11, weight: selected ? .semibold : .medium))
                    .foregroundStyle(selected ? p.onSurface : p.onSurfaceVariant)
            }
            .padding(.vertical, 4)
        }
        .buttonStyle(.plain)
    }
}

// MARK: - 1. Overview Tab
struct OverviewTab: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                M3Card(padding: 20, containerLevel: 1) {
                    HStack(alignment: .center) {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("服务端运行正常")
                                .font(.system(size: 20, weight: .bold))
                                .foregroundStyle(p.onSurface)
                            Text("监听地址：\(client.status?.bind_addr ?? "--")  ·  PID \(client.status?.pid ?? 0)")
                                .font(.system(size: 13, design: .monospaced))
                                .foregroundStyle(p.onSurfaceVariant)
                        }
                        Spacer()
                        HStack(spacing: 8) {
                            Button("打开主站") {
                                if let u = URL(string: client.serverURL) {
                                    NSWorkspace.shared.open(u)
                                }
                            }
                            .buttonStyle(M3ButtonStyle(variant: .outlined))

                            Button("打开内置浏览器") {
                                ui.activeTab = .chromium
                                client.connectChromiumWS()
                            }
                            .buttonStyle(M3ButtonStyle(variant: .filled))
                        }
                    }
                }

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 14)], spacing: 14) {
                    statCard("运行时长", formatUptime(client.status?.uptime_secs ?? 0), "持续在线")
                    statCard(
                        "内容库统计",
                        "\(client.status?.counts.moments ?? 0) / \(client.status?.counts.diaries ?? 0) / \(client.status?.counts.albums ?? 0)",
                        "说说 / 日志 / 相册 · 访客 \(client.status?.counts.users ?? 0)"
                    )
                    statCard(
                        "数据库体积",
                        formatBytes((client.status?.sanctuary_db_size ?? 0) + (client.status?.content_db_size ?? 0)),
                        "zone_source/database/"
                    )
                    statCard(
                        "内置 Chromium",
                        client.chromiumStatus.status,
                        client.chromiumStatus.running ? "CDP :\(client.chromiumStatus.port)" : "未启动无头实例"
                    )
                }

                M3Card(padding: 18, containerLevel: 0) {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("快捷入口")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.onSurfaceVariant)
                        HStack(spacing: 10) {
                            Button("编辑服务器配置") { ui.activeTab = .settings }
                                .buttonStyle(M3ButtonStyle(variant: .tonal))
                            Button("查看命令行输出") { ui.activeTab = .logs }
                                .buttonStyle(M3ButtonStyle(variant: .tonal))
                            Button("管理项目文件") { ui.activeTab = .files }
                                .buttonStyle(M3ButtonStyle(variant: .tonal))
                        }
                        if let root = client.status?.root_dir, !root.isEmpty {
                            Text("项目根目录：\(root)")
                                .font(.system(size: 11.5, design: .monospaced))
                                .foregroundStyle(p.onSurfaceVariant)
                                .textSelection(.enabled)
                        }
                    }
                }
            }
        }
    }

    private func statCard(_ title: String, _ value: String, _ sub: String) -> some View {
        let p = M3Palette.current(scheme)
        return M3Card(padding: 16, containerLevel: 1) {
            VStack(alignment: .leading, spacing: 6) {
                Text(title)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.onSurfaceVariant)
                Text(value)
                    .font(.system(size: 20, weight: .bold, design: .rounded))
                    .foregroundStyle(p.onSurface)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
                Text(sub)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.onSurfaceVariant)
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

// MARK: - 2. Settings Tab
struct SettingsTab: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    let cardStyles = ["default", "rain", "stars", "ocean", "sunshine", "snow", "sakura", "meadow"]

    var body: some View {
        let p = M3Palette.current(scheme)
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                M3Chip(title: "setting.json（服务与同步）", selected: ui.settingsSubTab == 0) { ui.settingsSubTab = 0 }
                M3Chip(title: "zone_setting.toml（空间展示）", selected: ui.settingsSubTab == 1) { ui.settingsSubTab = 1 }
                Spacer()
                Button(ui.showPasswords ? "隐藏密码" : "显示密码") { ui.showPasswords.toggle() }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                Button("重新读取") { Task { await client.loadSettings() } }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                Button("保存配置") {
                    Task {
                        if ui.settingsSubTab == 0 { await client.saveAppSettings() }
                        else { await client.saveZoneSettings() }
                    }
                }
                .buttonStyle(M3ButtonStyle(variant: .filled, compact: true))
            }

            ScrollView {
                if ui.settingsSubTab == 0 {
                    M3Card(padding: 20) {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 300), spacing: 16)], spacing: 14) {
                            field("owner_username（博主用户名，改后需重启）", $client.appSetting.owner_username)
                            secretField("owner_secret（管理密钥，改后需重启）", $client.appSetting.owner_secret)
                            field("supabase_url", $client.appSetting.supabase_url)
                            secretField("supabase_publishable_key", $client.appSetting.supabase_publishable_key)
                            field("x_username", $client.appSetting.x_username)
                            secretField("x_bearer_token", $client.appSetting.x_bearer_token)
                            field("x_rss_url", $client.appSetting.x_rss_url)
                            intField("x_max_results（0=不限，-1=关闭）", $client.appSetting.x_max_results)
                            field("x_since_date（YYYYMMDD）", $client.appSetting.x_since_date)
                            field("qq_number", $client.appSetting.qq_number)
                            secretField("qq_password", $client.appSetting.qq_password)
                            field("qzone_chromium_path（留空自动探测）", $client.appSetting.qzone_chromium_path)
                            field("qzone_base_url", $client.appSetting.qzone_base_url)
                            field("qzone_media_album_name（私密媒体相册名）", $client.appSetting.qzone_media_album_name)
                            intField("qzone_moments_max（0=不限，-1=关闭）", $client.appSetting.qzone_moments_max)
                            intField("qzone_diaries_max（0=不限，-1=关闭）", $client.appSetting.qzone_diaries_max)
                            intField("qzone_albums_max（0=不限，-1=关闭）", $client.appSetting.qzone_albums_max)
                            field("qzone_since_date（YYYYMMDD）", $client.appSetting.qzone_since_date)
                        }
                    }
                } else {
                    M3Card(padding: 20) {
                        VStack(alignment: .leading, spacing: 16) {
                            LazyVGrid(columns: [GridItem(.adaptive(minimum: 280), spacing: 16)], spacing: 14) {
                                field("blog_name（站点标题）", $client.zoneSetting.blog_name)
                                field("nickname（博主昵称）", $client.zoneSetting.nickname)
                                field("avatar（头像文件名）", $client.zoneSetting.avatar)
                                field("badge（徽章文字）", $client.zoneSetting.badge)
                                field("bio（个人简介）", $client.zoneSetting.bio)
                                VStack(alignment: .leading, spacing: 6) {
                                    Text("moment_card_style（卡片主题）")
                                        .font(.system(size: 12, weight: .medium))
                                        .foregroundStyle(p.onSurfaceVariant)
                                    Picker("", selection: $client.zoneSetting.moment_card_style) {
                                        ForEach(cardStyles, id: \.self) { Text($0).tag($0) }
                                    }
                                    .labelsHidden()
                                }
                            }

                            VStack(alignment: .leading, spacing: 6) {
                                Text("intro_md（首页 Markdown 介绍）")
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(p.onSurfaceVariant)
                                TextEditor(text: $client.zoneSetting.intro_md)
                                    .font(.system(size: 13, design: .monospaced))
                                    .frame(height: 150)
                                    .padding(6)
                                    .background(p.surface)
                                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(p.outlineVariant, lineWidth: 1))
                            }

                            VStack(alignment: .leading, spacing: 10) {
                                HStack {
                                    Text("socials（社交链接）")
                                        .font(.system(size: 12, weight: .medium))
                                        .foregroundStyle(p.onSurfaceVariant)
                                    Spacer()
                                    Button("+ 添加链接") {
                                        client.zoneSetting.socials.append(SocialLink(name: "", url: ""))
                                    }
                                    .buttonStyle(M3ButtonStyle(variant: .tonal, compact: true))
                                }

                                ForEach($client.zoneSetting.socials) { $item in
                                    HStack(spacing: 8) {
                                        TextField("名称（留空自动识别）", text: $item.name)
                                            .textFieldStyle(M3TextFieldStyle())
                                            .frame(maxWidth: 200)
                                        TextField("https://...", text: $item.url)
                                            .textFieldStyle(M3TextFieldStyle())
                                        Button("删除") {
                                            client.zoneSetting.socials.removeAll { $0.id == item.id }
                                        }
                                        .buttonStyle(M3ButtonStyle(variant: .danger, compact: true))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func field(_ label: String, _ binding: Binding<String>) -> some View {
        let p = M3Palette.current(scheme)
        return VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(p.onSurfaceVariant)
            TextField("", text: binding).textFieldStyle(M3TextFieldStyle())
        }
    }

    private func secretField(_ label: String, _ binding: Binding<String>) -> some View {
        let p = M3Palette.current(scheme)
        return VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(p.onSurfaceVariant)
            Group {
                if ui.showPasswords {
                    TextField("", text: binding)
                } else {
                    SecureField("", text: binding)
                }
            }
            .textFieldStyle(M3TextFieldStyle())
        }
    }

    private func intField(_ label: String, _ binding: Binding<Int>) -> some View {
        let p = M3Palette.current(scheme)
        return VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(p.onSurfaceVariant)
            TextField("", value: binding, format: .number).textFieldStyle(M3TextFieldStyle())
        }
    }
}

// MARK: - 3. Live Logs Tab
struct LogsTab: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var filteredLogs: [LogEntry] {
        client.logs.filter { e in
            if ui.levelFilter != "ALL" && e.level != ui.levelFilter { return false }
            let q = ui.searchText.trimmingCharacters(in: .whitespaces).lowercased()
            if !q.isEmpty && !e.message.lowercased().contains(q) { return false }
            return true
        }
    }

    var body: some View {
        let p = M3Palette.current(scheme)
        VStack(spacing: 12) {
            HStack(spacing: 8) {
                ForEach(["ALL", "INFO", "WARN", "ERROR"], id: \.self) { lvl in
                    M3Chip(title: lvl == "ALL" ? "全部" : lvl, selected: ui.levelFilter == lvl) {
                        ui.levelFilter = lvl
                    }
                }
                TextField("搜索日志关键字...", text: $ui.searchText)
                    .textFieldStyle(M3TextFieldStyle())
                    .frame(minWidth: 180)
                Toggle("自动滚动", isOn: $ui.autoScroll)
                    .toggleStyle(.checkbox)
                    .font(.system(size: 12))
                Button("复制全部") {
                    let text = filteredLogs.map { "[\($0.time_str)] [\($0.level)] \($0.message)" }.joined(separator: "\n")
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    client.showToast("已复制 \(filteredLogs.count) 条日志")
                }
                .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                Button("清空") { Task { await client.clearLogs() } }
                    .buttonStyle(M3ButtonStyle(variant: .danger, compact: true))
            }

            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        ForEach(filteredLogs) { entry in
                            HStack(alignment: .top, spacing: 10) {
                                Text(entry.time_str)
                                    .foregroundStyle(p.onSurfaceVariant.opacity(0.65))
                                    .frame(width: 66, alignment: .leading)
                                Text(entry.level)
                                    .fontWeight(.bold)
                                    .foregroundStyle(levelColor(entry.level, p))
                                    .frame(width: 44, alignment: .leading)
                                Text(entry.message)
                                    .foregroundStyle(p.onSurface)
                                    .textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .font(.system(size: 12, design: .monospaced))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 2)
                            .id(entry.id)
                        }
                    }
                    .padding(.vertical, 8)
                }
                .background(p.surface)
                .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(p.outlineVariant.opacity(0.6), lineWidth: 1))
                .onChange(of: client.logs.count) { _, _ in
                    if ui.autoScroll, let last = filteredLogs.last {
                        withAnimation(.easeOut(duration: 0.12)) {
                            proxy.scrollTo(last.id, anchor: .bottom)
                        }
                    }
                }
            }
        }
    }

    private func levelColor(_ lvl: String, _ p: M3Palette) -> Color {
        switch lvl {
        case "WARN": return p.warn
        case "ERROR": return p.error
        default: return p.primary
        }
    }
}

// MARK: - 4. Files Manager Tab
struct FilesTab: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        HStack(spacing: 14) {
            M3Card(padding: 0) {
                VStack(spacing: 0) {
                    HStack(spacing: 6) {
                        Button { goParent() } label: { Image(systemName: "arrow.up") }
                            .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                        Button { Task { await client.loadDir(client.currentDir) } } label: { Image(systemName: "arrow.clockwise") }
                            .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                        Text("/\(client.currentDir)")
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(p.onSurfaceVariant)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                        Button("+ 目录") {
                            ui.newFolderName = ""
                            ui.showMkdirPrompt = true
                        }
                        .buttonStyle(M3ButtonStyle(variant: .tonal, compact: true))
                        Button("上传") { pickAndUploadFile() }
                            .buttonStyle(M3ButtonStyle(variant: .filled, compact: true))
                    }
                    .padding(10)
                    .overlay(alignment: .bottom) { Rectangle().fill(p.outlineVariant.opacity(0.45)).frame(height: 1) }

                    List(client.files) { entry in
                        HStack(spacing: 10) {
                            Image(systemName: iconName(for: entry))
                                .foregroundStyle(entry.is_dir ? p.primary : p.onSurfaceVariant)
                                .frame(width: 18)
                            Text(entry.name)
                                .font(.system(size: 13))
                                .foregroundStyle(p.onSurface)
                                .lineLimit(1)
                            Spacer()
                            Text(entry.is_dir ? "目录" : formatBytes(entry.size))
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(p.onSurfaceVariant)
                        }
                        .padding(.vertical, 4)
                        .padding(.horizontal, 6)
                        .background(ui.selectedEntry?.path == entry.path ? p.secondaryContainer.opacity(0.75) : Color.clear)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .contentShape(Rectangle())
                        .onTapGesture {
                            if entry.is_dir {
                                Task { await client.loadDir(entry.path) }
                            } else {
                                openPreview(entry)
                            }
                        }
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                    }
                    .listStyle(.plain)
                    .scrollContentBackground(.hidden)
                }
            }
            .frame(minWidth: 320, maxWidth: 460)

            M3Card(padding: 0) {
                VStack(spacing: 0) {
                    HStack(spacing: 8) {
                        Text(ui.selectedEntry.map { "/\($0.path)" } ?? "选择左侧文件以预览或编辑")
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(p.onSurfaceVariant)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                        if let entry = ui.selectedEntry {
                            if entry.kind == "text" {
                                Button("保存修改") {
                                    Task { _ = await client.writeFile(path: entry.path, content: ui.editorContent) }
                                }
                                .buttonStyle(M3ButtonStyle(variant: .filled, compact: true))
                            }
                            Button("重命名") {
                                ui.renameTarget = entry.name
                                ui.showRenamePrompt = true
                            }
                            .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                            Button("删除") {
                                Task {
                                    if await client.deleteFile(path: entry.path) {
                                        ui.selectedEntry = nil
                                        ui.previewImage = nil
                                        ui.videoPlayer = nil
                                        ui.editorContent = ""
                                    }
                                }
                            }
                            .buttonStyle(M3ButtonStyle(variant: .danger, compact: true))
                        }
                    }
                    .padding(10)
                    .overlay(alignment: .bottom) { Rectangle().fill(p.outlineVariant.opacity(0.45)).frame(height: 1) }

                    Group {
                        if ui.isLoadingPreview {
                            ProgressView("加载中...")
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                        } else if let entry = ui.selectedEntry {
                            if entry.kind == "text" {
                                TextEditor(text: $ui.editorContent)
                                    .font(.system(size: 12.5, design: .monospaced))
                                    .padding(8)
                                    .background(p.surface)
                            } else if entry.kind == "image", let img = ui.previewImage {
                                Image(nsImage: img)
                                    .resizable()
                                    .aspectRatio(contentMode: .fit)
                                    .padding(12)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                            } else if (entry.kind == "video" || entry.kind == "audio"), let player = ui.videoPlayer {
                                VideoPlayer(player: player)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                                    .padding(8)
                            } else {
                                VStack(spacing: 8) {
                                    Image(systemName: "doc.fill").font(.system(size: 32)).foregroundStyle(p.onSurfaceVariant)
                                    Text("\(entry.name) (\(formatBytes(entry.size)))")
                                        .foregroundStyle(p.onSurface)
                                    Text("该类型文件暂不支持内联预览")
                                        .font(.system(size: 12))
                                        .foregroundStyle(p.onSurfaceVariant)
                                }
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                            }
                        } else {
                            Text("支持在线编辑文本 / JSON / TOML / MD / 日志，以及原生预览图片与视频")
                                .font(.system(size: 13))
                                .foregroundStyle(p.onSurfaceVariant)
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity)
        }
        .alert("新建文件夹", isPresented: $ui.showMkdirPrompt) {
            TextField("文件夹名称", text: $ui.newFolderName)
            Button("取消", role: .cancel) {}
            Button("创建") {
                let name = ui.newFolderName.trimmingCharacters(in: .whitespaces)
                if !name.isEmpty {
                    let full = client.currentDir.isEmpty ? name : "\(client.currentDir)/\(name)"
                    Task { _ = await client.mkdir(path: full) }
                }
            }
        }
        .alert("重命名", isPresented: $ui.showRenamePrompt) {
            TextField("新名称", text: $ui.renameTarget)
            Button("取消", role: .cancel) {}
            Button("确定") {
                guard let entry = ui.selectedEntry else { return }
                let name = ui.renameTarget.trimmingCharacters(in: .whitespaces)
                if !name.isEmpty && name != entry.name {
                    let parent = entry.path.contains("/") ? String(entry.path.prefix(upTo: entry.path.lastIndex(of: "/")!)) : ""
                    let to = parent.isEmpty ? name : "\(parent)/\(name)"
                    Task {
                        if await client.rename(from: entry.path, to: to) {
                            ui.selectedEntry = nil
                        }
                    }
                }
            }
        }
    }

    private func goParent() {
        guard !client.currentDir.isEmpty else { return }
        let next = client.currentDir.contains("/")
            ? String(client.currentDir.prefix(upTo: client.currentDir.lastIndex(of: "/")!))
            : ""
        Task { await client.loadDir(next) }
    }

    private func openPreview(_ entry: FileEntry) {
        ui.selectedEntry = entry
        ui.previewImage = nil
        ui.videoPlayer?.pause()
        ui.videoPlayer = nil
        ui.editorContent = ""
        ui.isLoadingPreview = true

        Task {
            defer { ui.isLoadingPreview = false }
            if entry.kind == "text" {
                ui.editorContent = await client.readFile(entry.path) ?? ""
            } else if entry.kind == "image" {
                if let data = await client.fetchRawData(path: entry.path) {
                    ui.previewImage = NSImage(data: data)
                }
            } else if entry.kind == "video" || entry.kind == "audio" {
                if let url = client.rawVideoURL(path: entry.path) {
                    let headers = ["X-Owner-Secret": client.ownerSecret.trimmingCharacters(in: .whitespacesAndNewlines)]
                    let asset = AVURLAsset(url: url, options: ["AVURLAssetHTTPHeaderFieldsKey": headers])
                    ui.videoPlayer = AVPlayer(playerItem: AVPlayerItem(asset: asset))
                }
            }
        }
    }

    private func pickAndUploadFile() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        if panel.runModal() == .OK {
            Task {
                for url in panel.urls {
                    await client.uploadLocalFile(url)
                }
            }
        }
    }

    private func iconName(for entry: FileEntry) -> String {
        if entry.is_dir { return "folder.fill" }
        switch entry.kind {
        case "image": return "photo.fill"
        case "video": return "film.fill"
        case "audio": return "music.note"
        case "db": return "cylinder.split.1x2.fill"
        case "text": return "doc.text.fill"
        default: return "doc.fill"
        }
    }
}

// MARK: - 5. Embedded Headless Chromium Tab
struct ChromiumTab: View {
    @EnvironmentObject var client: AdminClient
    @EnvironmentObject var ui: AdminUIState
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        VStack(spacing: 12) {
            HStack(spacing: 8) {
                Button { client.sendChromiumCommand(["type": "nav", "action": "back"]) } label: { Image(systemName: "chevron.left") }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                Button { client.sendChromiumCommand(["type": "nav", "action": "forward"]) } label: { Image(systemName: "chevron.right") }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))
                Button { client.sendChromiumCommand(["type": "nav", "action": "reload"]) } label: { Image(systemName: "arrow.clockwise") }
                    .buttonStyle(M3ButtonStyle(variant: .outlined, compact: true))

                TextField("https://user.qzone.qq.com", text: $ui.urlInput)
                    .textFieldStyle(M3TextFieldStyle())
                    .onSubmit {
                        client.sendChromiumCommand(["type": "nav", "action": "goto", "url": ui.urlInput])
                    }

                Button("前往") {
                    client.sendChromiumCommand(["type": "nav", "action": "goto", "url": ui.urlInput])
                }
                .buttonStyle(M3ButtonStyle(variant: .tonal, compact: true))

                Button("启动") {
                    Task { await client.startChromium(url: ui.urlInput.isEmpty ? nil : ui.urlInput) }
                }
                .buttonStyle(M3ButtonStyle(variant: .filled, compact: true))

                Button("关闭") {
                    Task { await client.stopChromium() }
                }
                .buttonStyle(M3ButtonStyle(variant: .danger, compact: true))
            }

            ZStack {
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .fill(Color(white: 0.05))
                    .overlay(
                        RoundedRectangle(cornerRadius: 20, style: .continuous)
                            .stroke(p.outlineVariant.opacity(0.6), lineWidth: 1)
                    )

                if client.chromiumStatus.running || client.chromiumFrame != nil {
                    ChromiumViewport(image: client.chromiumFrame) { cmd in
                        client.sendChromiumCommand(cmd)
                    }
                    .clipShape(RoundedRectangle(cornerRadius: 19, style: .continuous))
                } else {
                    VStack(spacing: 10) {
                        Image(systemName: "globe")
                            .font(.system(size: 38))
                            .foregroundStyle(p.onSurfaceVariant)
                        Text("无头 Chromium 当前未运行")
                            .font(.system(size: 16, weight: .semibold))
                            .foregroundStyle(p.onSurface)
                        Text("点击右上角「启动」，或在同步 QQ 空间需要验证时自动挂载到此处。\n画面全程内嵌在桌面端窗口内，不再单独弹出浏览器窗口。")
                            .font(.system(size: 12.5))
                            .foregroundStyle(p.onSurfaceVariant)
                            .multilineTextAlignment(.center)
                    }
                    .padding()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            HStack(spacing: 8) {
                TextField("粘贴中文、长文本或密码，按回车发送到页面当前焦点...", text: $ui.imeText)
                    .textFieldStyle(M3TextFieldStyle())
                    .onSubmit { sendIME() }
                Button("发送") { sendIME() }
                    .buttonStyle(M3ButtonStyle(variant: .tonal, compact: true))
                Text(client.chromiumStatus.status)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.onSurfaceVariant)
                    .frame(minWidth: 70, alignment: .trailing)
            }
        }
        .onAppear {
            client.connectChromiumWS()
            if ui.urlInput.isEmpty { ui.urlInput = client.chromiumURL }
        }
        .onChange(of: client.chromiumURL) { _, newVal in
            if !newVal.isEmpty { ui.urlInput = newVal }
        }
    }

    private func sendIME() {
        guard !ui.imeText.isEmpty else { return }
        client.sendChromiumCommand(["type": "insert_text", "text": ui.imeText])
        ui.imeText = ""
        client.showToast("已发送到页面")
    }
}
