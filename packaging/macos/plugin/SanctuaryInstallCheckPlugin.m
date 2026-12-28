#import <Cocoa/Cocoa.h>
#import <InstallerPlugins/InstallerPlugins.h>

typedef NS_ENUM(NSInteger, SanctuaryInstallState) {
    SanctuaryInstallStateNone = 0,
    SanctuaryInstallStateSame = 1,
    SanctuaryInstallStateOlder = 2,
    SanctuaryInstallStateNewer = 3,
};

static NSString *const kSanctuaryInstallerLangKey = @"SanctuaryInstallerLang";

static BOOL SanctuaryDetectDefaultIsZh(void) {
    NSString *saved = [[NSUserDefaults standardUserDefaults] stringForKey:kSanctuaryInstallerLangKey];
    if ([saved isEqualToString:@"zh"]) return YES;
    if ([saved isEqualToString:@"en"]) return NO;
    NSString *first = [NSLocale preferredLanguages].firstObject;
    return first != nil && [[first lowercaseString] hasPrefix:@"zh"];
}

@interface SanctuaryInstallCheckPane : InstallerPane {
    NSView *_customContentView;
    NSTextField *_titleLabel;
    NSTextField *_detailLabel;
    NSTextField *_statusLabel;
    NSButton *_langButton;
    NSButton *_purgeCheckbox;
    NSButton *_primaryButton;
    NSButton *_uninstallButton;
    BOOL _isZh;
    BOOL _proceedAuthorized;
    BOOL _uninstalledDone;
    BOOL _lastActionFailed;
    NSString *_lastErrMsg;
    NSString *_installedPath;
    NSString *_installedVersion;
    NSString *_packageVersion;
    SanctuaryInstallState _installState;
}
- (instancetype)initWithSection:(id)parent
                          state:(SanctuaryInstallState)state
                  installedPath:(NSString *)installedPath
               installedVersion:(NSString *)installedVersion
                 packageVersion:(NSString *)packageVersion;
@end

@implementation SanctuaryInstallCheckPane

- (instancetype)initWithSection:(id)parent
                          state:(SanctuaryInstallState)state
                  installedPath:(NSString *)installedPath
               installedVersion:(NSString *)installedVersion
                 packageVersion:(NSString *)packageVersion {
    self = [super initWithSection:parent];
    if (self) {
        _installState = state;
        _installedPath = [installedPath copy];
        _installedVersion = [installedVersion copy];
        _packageVersion = [packageVersion copy];
        _isZh = SanctuaryDetectDefaultIsZh();
        _proceedAuthorized = NO;
        _uninstalledDone = NO;
        _lastActionFailed = NO;
        _lastErrMsg = nil;
    }
    return self;
}

- (NSString *)title {
    if (_isZh) {
        if (_installState == SanctuaryInstallStateSame) return @"检测到已安装相同版本";
        if (_installState == SanctuaryInstallStateOlder) return @"检测到已安装较旧版本";
        return @"检测到已安装版本";
    } else {
        if (_installState == SanctuaryInstallStateSame) return @"Same Version Detected";
        if (_installState == SanctuaryInstallStateOlder) return @"Older Version Detected";
        return @"Existing Installation Detected";
    }
}

- (void)applyLocalizedTexts {
    _langButton.title = _isZh ? @"English" : @"中文";
    _purgeCheckbox.title = _isZh
        ? @"卸载时同时删除配置文件、数据库、日志与文档"
        : @"Also delete configuration, database, logs, and docs when uninstalling";
    _uninstallButton.title = _isZh ? @"卸载" : @"Uninstall";

    if (_uninstalledDone) {
        _primaryButton.title = _isZh ? @"重新安装" : @"Reinstall";
    } else if (_installState == SanctuaryInstallStateOlder) {
        _primaryButton.title = _isZh ? @"更新" : @"Update";
    } else if (_installState == SanctuaryInstallStateNewer) {
        _primaryButton.title = _isZh ? @"降级覆盖" : @"Downgrade";
    } else {
        _primaryButton.title = _isZh ? @"覆盖安装" : @"Overwrite";
    }

    if (_installState == SanctuaryInstallStateSame) {
        _titleLabel.stringValue = _isZh
            ? [NSString stringWithFormat:@"本机已安装相同版本（v%@）", _installedVersion]
            : [NSString stringWithFormat:@"Same version already installed (v%@)", _installedVersion];
        _detailLabel.stringValue = _isZh
            ? [NSString stringWithFormat:
                @"已检测到现有安装：%@\n\n当前安装包版本与已安装版本一致（v%@）。请选择要执行的操作：\n• 覆盖安装：保留现有用户数据并重新安装程序\n• 卸载：从本机移除 Sanctuary Core",
                _installedPath, _packageVersion]
            : [NSString stringWithFormat:
                @"Existing installation found at: %@\n\nThe installer version matches the installed version (v%@). Choose an action:\n• Overwrite: Keep existing user data and reinstall\n• Uninstall: Remove Sanctuary Core from this Mac",
                _installedPath, _packageVersion];
    } else if (_installState == SanctuaryInstallStateOlder) {
        _titleLabel.stringValue = _isZh
            ? [NSString stringWithFormat:@"本机已安装较旧版本（v%@ → v%@）", _installedVersion, _packageVersion]
            : [NSString stringWithFormat:@"Older version detected (v%@ → v%@)", _installedVersion, _packageVersion];
        _detailLabel.stringValue = _isZh
            ? [NSString stringWithFormat:
                @"已检测到现有安装：%@\n\n当前安装包版本（v%@）高于本机已安装版本（v%@）。请选择要执行的操作：\n• 更新：保留现有用户数据并升级到新版本\n• 卸载：从本机移除 Sanctuary Core",
                _installedPath, _packageVersion, _installedVersion]
            : [NSString stringWithFormat:
                @"Existing installation found at: %@\n\nThe installer version (v%@) is newer than the installed version (v%@). Choose an action:\n• Update: Keep existing user data and upgrade\n• Uninstall: Remove Sanctuary Core from this Mac",
                _installedPath, _packageVersion, _installedVersion];
    } else {
        _titleLabel.stringValue = _isZh
            ? [NSString stringWithFormat:@"本机已安装较新版本（v%@）", _installedVersion]
            : [NSString stringWithFormat:@"Newer version already installed (v%@)", _installedVersion];
        _detailLabel.stringValue = _isZh
            ? [NSString stringWithFormat:
                @"已检测到现有安装：%@\n\n当前安装包版本（v%@）低于已安装版本（v%@）。您可以选择降级覆盖或卸载。",
                _installedPath, _packageVersion, _installedVersion]
            : [NSString stringWithFormat:
                @"Existing installation found at: %@\n\nThe installer version (v%@) is older than the installed version (v%@). You may downgrade or uninstall.",
                _installedPath, _packageVersion, _installedVersion];
    }

    if (_uninstalledDone) {
        _statusLabel.stringValue = _isZh
            ? @"已完成卸载并移除应用本体。您可以点击「重新安装」继续安装，或直接关闭本安装程序。"
            : @"Uninstallation complete and application bundle removed. Click \"Reinstall\" to install again or close the installer.";
        _statusLabel.textColor = [NSColor controlAccentColor];
    } else if (_lastActionFailed) {
        _statusLabel.stringValue = _isZh
            ? [NSString stringWithFormat:@"卸载失败：%@", _lastErrMsg ?: @"未知错误"]
            : [NSString stringWithFormat:@"Uninstall failed: %@", _lastErrMsg ?: @"Unknown error"];
        _statusLabel.textColor = [NSColor systemRedColor];
    }
}

- (void)toggleLanguage:(id)sender {
    (void)sender;
    _isZh = !_isZh;
    [[NSUserDefaults standardUserDefaults] setObject:(_isZh ? @"zh" : @"en")
                                              forKey:kSanctuaryInstallerLangKey];
    [[NSUserDefaults standardUserDefaults] synchronize];
    [self applyLocalizedTexts];
}

- (void)buildUI {
    NSView *container = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 418, 330)];
    container.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;

    NSTextField *titleLabel = [NSTextField labelWithString:@""];
    titleLabel.translatesAutoresizingMaskIntoConstraints = NO;
    titleLabel.font = [NSFont systemFontOfSize:17.0 weight:NSFontWeightSemibold];
    titleLabel.textColor = [NSColor labelColor];

    NSButton *langButton = [NSButton buttonWithTitle:@""
                                              target:self
                                              action:@selector(toggleLanguage:)];
    langButton.translatesAutoresizingMaskIntoConstraints = NO;
    langButton.bezelStyle = NSBezelStyleRounded;
    langButton.controlSize = NSControlSizeSmall;
    langButton.font = [NSFont systemFontOfSize:11.5];

    NSTextField *detailLabel = [NSTextField wrappingLabelWithString:@""];
    detailLabel.translatesAutoresizingMaskIntoConstraints = NO;
    detailLabel.font = [NSFont systemFontOfSize:13.5];
    detailLabel.textColor = [NSColor secondaryLabelColor];

    NSButton *purgeCheckbox = [NSButton checkboxWithTitle:@""
                                                   target:nil
                                                   action:nil];
    purgeCheckbox.translatesAutoresizingMaskIntoConstraints = NO;
    purgeCheckbox.state = NSControlStateValueOff;

    NSButton *primaryButton = [NSButton buttonWithTitle:@""
                                                 target:self
                                                 action:@selector(handlePrimaryAction:)];
    primaryButton.translatesAutoresizingMaskIntoConstraints = NO;
    primaryButton.bezelStyle = NSBezelStyleRounded;
    primaryButton.keyEquivalent = @"";

    NSButton *uninstallButton = [NSButton buttonWithTitle:@""
                                                   target:self
                                                   action:@selector(handleUninstallAction:)];
    uninstallButton.translatesAutoresizingMaskIntoConstraints = NO;
    uninstallButton.bezelStyle = NSBezelStyleRounded;
    uninstallButton.hasDestructiveAction = YES;

    NSTextField *statusLabel = [NSTextField wrappingLabelWithString:@""];
    statusLabel.translatesAutoresizingMaskIntoConstraints = NO;
    statusLabel.font = [NSFont systemFontOfSize:12.5];
    statusLabel.textColor = [NSColor secondaryLabelColor];

    [container addSubview:titleLabel];
    [container addSubview:langButton];
    [container addSubview:detailLabel];
    [container addSubview:purgeCheckbox];
    [container addSubview:primaryButton];
    [container addSubview:uninstallButton];
    [container addSubview:statusLabel];

    [NSLayoutConstraint activateConstraints:@[
        [langButton.topAnchor constraintEqualToAnchor:container.topAnchor constant:20.0],
        [langButton.trailingAnchor constraintEqualToAnchor:container.trailingAnchor constant:-16.0],

        [titleLabel.centerYAnchor constraintEqualToAnchor:langButton.centerYAnchor],
        [titleLabel.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:16.0],
        [titleLabel.trailingAnchor constraintLessThanOrEqualToAnchor:langButton.leadingAnchor constant:-8.0],

        [detailLabel.topAnchor constraintEqualToAnchor:titleLabel.bottomAnchor constant:14.0],
        [detailLabel.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:16.0],
        [detailLabel.trailingAnchor constraintEqualToAnchor:container.trailingAnchor constant:-16.0],

        [purgeCheckbox.topAnchor constraintEqualToAnchor:detailLabel.bottomAnchor constant:18.0],
        [purgeCheckbox.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:16.0],
        [purgeCheckbox.trailingAnchor constraintEqualToAnchor:container.trailingAnchor constant:-16.0],

        [primaryButton.topAnchor constraintEqualToAnchor:purgeCheckbox.bottomAnchor constant:18.0],
        [primaryButton.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:16.0],
        [primaryButton.widthAnchor constraintGreaterThanOrEqualToConstant:110.0],

        [uninstallButton.centerYAnchor constraintEqualToAnchor:primaryButton.centerYAnchor],
        [uninstallButton.leadingAnchor constraintEqualToAnchor:primaryButton.trailingAnchor constant:14.0],
        [uninstallButton.widthAnchor constraintGreaterThanOrEqualToConstant:90.0],

        [statusLabel.topAnchor constraintEqualToAnchor:primaryButton.bottomAnchor constant:18.0],
        [statusLabel.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:16.0],
        [statusLabel.trailingAnchor constraintEqualToAnchor:container.trailingAnchor constant:-16.0],
    ]];

    _customContentView = container;
    _titleLabel = titleLabel;
    _langButton = langButton;
    _detailLabel = detailLabel;
    _purgeCheckbox = purgeCheckbox;
    _primaryButton = primaryButton;
    _uninstallButton = uninstallButton;
    _statusLabel = statusLabel;
    [self applyLocalizedTexts];
}

- (NSView *)contentView {
    if (!_customContentView) {
        [self buildUI];
    }
    return _customContentView;
}

- (void)handlePrimaryAction:(id)sender {
    (void)sender;
    _proceedAuthorized = YES;
    self.nextEnabled = YES;
    [self gotoNextPane];
}

- (NSString *)shellQuote:(NSString *)str {
    return [NSString stringWithFormat:@"'%@'", [str stringByReplacingOccurrencesOfString:@"'" withString:@"'\\''"]];
}

- (void)handleUninstallAction:(id)sender {
    (void)sender;
    NSFileManager *fm = [NSFileManager defaultManager];
    BOOL purgeData = (_purgeCheckbox.state == NSControlStateValueOn);
    NSString *home = NSHomeDirectory();

    NSMutableArray<NSString *> *appPaths = [NSMutableArray array];
    NSArray<NSString *> *possibleApps = @[
        @"/Applications/Sanctuary Core.app",
        [home stringByAppendingPathComponent:@"Applications/Sanctuary Core.app"],
    ];
    for (NSString *cand in possibleApps) {
        if ([fm fileExistsAtPath:cand] && ![appPaths containsObject:cand]) {
            [appPaths addObject:cand];
        }
    }
    if (_installedPath.length > 0 && [fm fileExistsAtPath:_installedPath] && ![appPaths containsObject:_installedPath]) {
        [appPaths addObject:_installedPath];
    }

    BOOL needAdmin = NO;
    for (NSString *p in appPaths) {
        if (![p hasPrefix:[home stringByAppendingString:@"/"]]) {
            needAdmin = YES;
            break;
        }
    }

    NSMutableString *script = [NSMutableString string];
    [script appendString:@"set -euo pipefail; "];
    [script appendString:@"pkill -TERM -x 'sanctuary-core' >/dev/null 2>&1 || true; sleep 1; "];
    [script appendString:@"QUARANTINE=$(mktemp -d /tmp/sanctuary-pkg-uninstall.XXXXXX); "];
    [script appendString:@"MOVED_SRC=(); MOVED_DST=(); "];
    [script appendString:@"rollback() { for ((i=${#MOVED_SRC[@]}-1; i>=0; i--)); do mv \"${MOVED_DST[$i]}\" \"${MOVED_SRC[$i]}\" >/dev/null 2>&1 || true; done; rm -rf \"$QUARANTINE\" >/dev/null 2>&1 || true; exit 1; }; "];
    [script appendString:@"trap rollback ERR; "];
    [script appendString:@"qmove() { local s=\"$1\"; if [[ -e \"$s\" || -L \"$s\" ]]; then local d=\"$QUARANTINE/item_${#MOVED_SRC[@]}\"; mv \"$s\" \"$d\"; MOVED_SRC+=(\"$s\"); MOVED_DST+=(\"$d\"); fi; }; "];

    for (NSString *p in appPaths) {
        [script appendFormat:@"qmove %@; ", [self shellQuote:p]];
    }
    [script appendFormat:@"qmove %@; ", [self shellQuote:[home stringByAppendingPathComponent:@"Desktop/Sanctuary Core"]]];

    if (purgeData) {
        NSArray<NSString *> *userDirs = @[
            [home stringByAppendingPathComponent:@"Library/Preferences/Sanctuary"],
            [home stringByAppendingPathComponent:@"Library/Application Support/Sanctuary"],
            [home stringByAppendingPathComponent:@"Library/Logs/Sanctuary"],
            [home stringByAppendingPathComponent:@"Documents/Sanctuary"],
        ];
        for (NSString *dir in userDirs) {
            [script appendFormat:@"qmove %@; ", [self shellQuote:dir]];
        }
    }

    [script appendString:@"pkgutil --forget org.sanctuary.core >/dev/null 2>&1 || true; "];
    [script appendFormat:@"pkgutil --volume %@ --forget org.sanctuary.core >/dev/null 2>&1 || true; ", [self shellQuote:home]];
    [script appendString:@"trap - ERR; rm -rf \"$QUARANTINE\"; "];

    BOOL success = NO;
    NSString *errMsg = nil;
    if (needAdmin) {
        NSString *escaped = [[script stringByReplacingOccurrencesOfString:@"\\" withString:@"\\\\"]
            stringByReplacingOccurrencesOfString:@"\"" withString:@"\\\""];
        NSString *appleScriptSrc = [NSString stringWithFormat:@"do shell script \"%@\" with administrator privileges", escaped];
        NSAppleScript *as = [[NSAppleScript alloc] initWithSource:appleScriptSrc];
        NSDictionary *errorDict = nil;
        NSAppleEventDescriptor *res = [as executeAndReturnError:&errorDict];
        if (res != nil && errorDict == nil) {
            success = YES;
        } else {
            errMsg = errorDict[NSAppleScriptErrorMessage]
                ?: (_isZh ? @"用户取消了管理员授权或卸载失败。" : @"Administrator authorization canceled or uninstall failed.");
        }
    } else {
        NSTask *task = [[NSTask alloc] init];
        task.launchPath = @"/bin/bash";
        task.arguments = @[@"-c", script];
        NSPipe *errPipe = [NSPipe pipe];
        task.standardError = errPipe;
        NSError *launchErr = nil;
        if ([task launchAndReturnError:&launchErr]) {
            [task waitUntilExit];
            if (task.terminationStatus == 0) {
                success = YES;
            } else {
                NSData *errData = [[errPipe fileHandleForReading] readDataToEndOfFile];
                NSString *stderrStr = [[NSString alloc] initWithData:errData encoding:NSUTF8StringEncoding];
                errMsg = stderrStr.length > 0
                    ? [stderrStr stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]]
                    : (_isZh
                        ? [NSString stringWithFormat:@"卸载脚本返回错误码：%d", task.terminationStatus]
                        : [NSString stringWithFormat:@"Uninstall script exited with status %d", task.terminationStatus]);
            }
        } else {
            errMsg = launchErr.localizedDescription
                ?: (_isZh ? @"无法启动卸载脚本。" : @"Failed to launch uninstall script.");
        }
    }

    if (success) {
        for (NSString *p in appPaths) {
            if ([fm fileExistsAtPath:p]) {
                success = NO;
                errMsg = _isZh
                    ? [NSString stringWithFormat:@"应用本体仍存在于 %@，请检查权限或关闭占用进程后重试。", p]
                    : [NSString stringWithFormat:@"Application bundle still exists at %@. Check permissions or close running processes.", p];
                break;
            }
        }
    }

    if (success) {
        _uninstalledDone = YES;
        _lastActionFailed = NO;
        _lastErrMsg = nil;
        _uninstallButton.enabled = NO;
        _purgeCheckbox.enabled = NO;
    } else {
        _lastActionFailed = YES;
        _lastErrMsg = [errMsg copy];
    }
    [self applyLocalizedTexts];
}

- (void)willEnterPane:(InstallerSectionDirection)dir {
    (void)dir;
    _isZh = SanctuaryDetectDefaultIsZh();
    if (!_customContentView) {
        [self buildUI];
    } else {
        [self applyLocalizedTexts];
    }
    self.nextEnabled = (_installState == SanctuaryInstallStateNewer) || _proceedAuthorized;
}

- (void)didEnterPane:(InstallerSectionDirection)dir {
    (void)dir;
    self.nextEnabled = (_installState == SanctuaryInstallStateNewer) || _proceedAuthorized;
}

- (BOOL)shouldExitPane:(InstallerSectionDirection)dir {
    if (dir == InstallerDirectionForward &&
        (_installState == SanctuaryInstallStateSame || _installState == SanctuaryInstallStateOlder) &&
        !_proceedAuthorized) {
        return NO;
    }
    return YES;
}

@end

@interface SanctuaryInstallCheckSection : InstallerSection {
    SanctuaryInstallCheckPane *_checkPane;
    SanctuaryInstallState _detectedState;
    NSString *_installedPath;
    NSString *_installedVersion;
    NSString *_packageVersion;
}
@end

@implementation SanctuaryInstallCheckSection

- (void)detectExistingInstallation {
    NSFileManager *fm = [NSFileManager defaultManager];
    NSString *home = NSHomeDirectory();
    NSArray<NSString *> *candidates = @[
        @"/Applications/Sanctuary Core.app",
        [home stringByAppendingPathComponent:@"Applications/Sanctuary Core.app"],
    ];

    NSString *pkgVer = [self.bundle objectForInfoDictionaryKey:@"SanctuaryPackageVersion"];
    if (!pkgVer || pkgVer.length == 0) {
        pkgVer = [self.bundle objectForInfoDictionaryKey:@"CFBundleShortVersionString"] ?: @"2.0.0-alpha.2";
    }
    _packageVersion = pkgVer;
    _detectedState = SanctuaryInstallStateNone;

    for (NSString *appPath in candidates) {
        NSString *plistPath = [appPath stringByAppendingPathComponent:@"Contents/Info.plist"];
        if (![fm fileExistsAtPath:plistPath]) {
            continue;
        }
        NSDictionary *info = [NSDictionary dictionaryWithContentsOfFile:plistPath];
        NSString *ver = info[@"CFBundleShortVersionString"];
        if (!ver || ver.length == 0) {
            ver = info[@"CFBundleVersion"] ?: @"0.0.0";
        }
        _installedPath = appPath;
        _installedVersion = ver;
        NSComparisonResult cmp = [ver compare:pkgVer options:NSNumericSearch];
        if (cmp == NSOrderedSame) {
            _detectedState = SanctuaryInstallStateSame;
        } else if (cmp == NSOrderedAscending) {
            _detectedState = SanctuaryInstallStateOlder;
        } else {
            _detectedState = SanctuaryInstallStateNewer;
        }
        break;
    }
}

- (BOOL)shouldLoad {
    [self detectExistingInstallation];
    return (_detectedState != SanctuaryInstallStateNone);
}

- (NSString *)title {
    return SanctuaryDetectDefaultIsZh() ? @"检测已安装版本" : @"Installation Check";
}

- (InstallerPane *)firstPane {
    if (!_checkPane) {
        _checkPane = [[SanctuaryInstallCheckPane alloc] initWithSection:self
                                                                  state:_detectedState
                                                          installedPath:_installedPath
                                                       installedVersion:_installedVersion
                                                         packageVersion:_packageVersion];
    }
    return _checkPane;
}

@end
