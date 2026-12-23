#import <Cocoa/Cocoa.h>
#import <InstallerPlugins/InstallerPlugins.h>

static NSString *const kSanctuaryInstallerLangKey = @"SanctuaryInstallerLang";

static BOOL SanctuaryLicenseDetectDefaultIsZh(void) {
    NSString *saved = [[NSUserDefaults standardUserDefaults] stringForKey:kSanctuaryInstallerLangKey];
    if ([saved isEqualToString:@"zh"]) return YES;
    if ([saved isEqualToString:@"en"]) return NO;
    NSString *first = [NSLocale preferredLanguages].firstObject;
    return first != nil && [[first lowercaseString] hasPrefix:@"zh"];
}

@interface SanctuaryLicensePane : InstallerPane {
    NSView *_customContentView;
    NSScrollView *_scrollView;
    NSTextView *_textView;
    NSTextField *_statusLabel;
    NSButton *_langButton;
    BOOL _isZh;
    BOOL _hasReachedBottom;
}
@end

@implementation SanctuaryLicensePane

- (instancetype)initWithSection:(id)parent {
    self = [super initWithSection:parent];
    if (self) {
        _isZh = SanctuaryLicenseDetectDefaultIsZh();
    }
    return self;
}

- (NSString *)title {
    return _isZh ? @"软件许可协议" : @"Software License Agreement";
}

- (NSAttributedString *)loadLicenseAttributedString {
    NSBundle *bundle = self.section.bundle;
    NSString *resName = _isZh ? @"LICENSE_AGREEMENT_zh" : @"LICENSE_AGREEMENT_en";
    NSURL *htmlURL = [bundle URLForResource:resName withExtension:@"html"];
    if (!htmlURL) {
        htmlURL = [bundle URLForResource:@"LICENSE_AGREEMENT" withExtension:@"html"];
    }
    if (htmlURL) {
        NSData *htmlData = [NSData dataWithContentsOfURL:htmlURL];
        if (htmlData.length > 0) {
            NSDictionary *opts = @{
                NSDocumentTypeDocumentAttribute: NSHTMLTextDocumentType,
                NSCharacterEncodingDocumentAttribute: @(NSUTF8StringEncoding),
            };
            NSError *err = nil;
            NSMutableAttributedString *attr = [[NSMutableAttributedString alloc]
                initWithData:htmlData
                     options:opts
          documentAttributes:nil
                       error:&err];
            if (attr.length > 0) {
                [attr addAttribute:NSForegroundColorAttributeName
                             value:[NSColor labelColor]
                             range:NSMakeRange(0, attr.length)];
                return attr;
            }
        }
    }
    NSDictionary *fallbackAttrs = @{
        NSFontAttributeName: [NSFont systemFontOfSize:13.0],
        NSForegroundColorAttributeName: [NSColor labelColor],
    };
    NSString *fallback = _isZh
        ? @"未能加载基础协议文档，请联系开发者。"
        : @"Failed to load the license agreement document.";
    return [[NSAttributedString alloc] initWithString:fallback attributes:fallbackAttrs];
}

- (void)applyLocalizedTextsAndReload:(BOOL)reloadDoc {
    _langButton.title = _isZh ? @"English" : @"中文";
    if (_hasReachedBottom) {
        _statusLabel.stringValue = _isZh
            ? @"已阅读完许可协议，点击「继续」即表示您同意本协议全部条款"
            : @"License read completely. Click \"Continue\" to agree to all terms.";
        _statusLabel.textColor = [NSColor controlAccentColor];
    } else {
        _statusLabel.stringValue = _isZh
            ? @"请向下滑动阅读完整协议，滑动至底部后即可点击「继续」"
            : @"Scroll to the bottom to read the full license before continuing.";
        _statusLabel.textColor = [NSColor secondaryLabelColor];
    }
    if (reloadDoc && _textView) {
        [_textView.textStorage setAttributedString:[self loadLicenseAttributedString]];
        [_textView scrollPoint:NSMakePoint(0, 0)];
    }
}

- (void)toggleLanguage:(id)sender {
    (void)sender;
    _isZh = !_isZh;
    [[NSUserDefaults standardUserDefaults] setObject:(_isZh ? @"zh" : @"en")
                                              forKey:kSanctuaryInstallerLangKey];
    [[NSUserDefaults standardUserDefaults] synchronize];
    [self applyLocalizedTextsAndReload:YES];
}

- (void)buildUI {
    NSView *container = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 418, 330)];
    container.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;

    NSScrollView *scrollView = [[NSScrollView alloc] initWithFrame:NSMakeRect(0, 32, 418, 298)];
    scrollView.translatesAutoresizingMaskIntoConstraints = NO;
    scrollView.hasVerticalScroller = YES;
    scrollView.hasHorizontalScroller = NO;
    scrollView.autohidesScrollers = NO;
    scrollView.borderType = NSBezelBorder;
    scrollView.drawsBackground = YES;
    scrollView.backgroundColor = [NSColor textBackgroundColor];

    NSTextView *textView = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 400, 298)];
    textView.minSize = NSMakeSize(0.0, 298.0);
    textView.maxSize = NSMakeSize(FLT_MAX, FLT_MAX);
    textView.verticallyResizable = YES;
    textView.horizontallyResizable = NO;
    textView.autoresizingMask = NSViewWidthSizable;
    textView.editable = NO;
    textView.selectable = YES;
    textView.drawsBackground = YES;
    textView.backgroundColor = [NSColor textBackgroundColor];
    textView.textContainerInset = NSMakeSize(12.0, 12.0);
    textView.textContainer.containerSize = NSMakeSize(390.0, FLT_MAX);
    textView.textContainer.widthTracksTextView = YES;

    scrollView.documentView = textView;

    scrollView.contentView.postsBoundsChangedNotifications = YES;
    [[NSNotificationCenter defaultCenter] addObserver:self
                                             selector:@selector(clipViewBoundsDidChange:)
                                                 name:NSViewBoundsDidChangeNotification
                                               object:scrollView.contentView];

    NSTextField *statusLabel = [NSTextField labelWithString:@""];
    statusLabel.translatesAutoresizingMaskIntoConstraints = NO;
    statusLabel.font = [NSFont systemFontOfSize:12.0 weight:NSFontWeightMedium];
    statusLabel.textColor = [NSColor secondaryLabelColor];
    statusLabel.lineBreakMode = NSLineBreakByTruncatingTail;

    NSButton *langButton = [NSButton buttonWithTitle:@""
                                              target:self
                                              action:@selector(toggleLanguage:)];
    langButton.translatesAutoresizingMaskIntoConstraints = NO;
    langButton.bezelStyle = NSBezelStyleRounded;
    langButton.controlSize = NSControlSizeSmall;
    langButton.font = [NSFont systemFontOfSize:11.5];

    [container addSubview:scrollView];
    [container addSubview:statusLabel];
    [container addSubview:langButton];

    [NSLayoutConstraint activateConstraints:@[
        [scrollView.topAnchor constraintEqualToAnchor:container.topAnchor],
        [scrollView.leadingAnchor constraintEqualToAnchor:container.leadingAnchor],
        [scrollView.trailingAnchor constraintEqualToAnchor:container.trailingAnchor],
        [scrollView.bottomAnchor constraintEqualToAnchor:langButton.topAnchor constant:-8.0],

        [langButton.trailingAnchor constraintEqualToAnchor:container.trailingAnchor constant:-2.0],
        [langButton.bottomAnchor constraintEqualToAnchor:container.bottomAnchor constant:-2.0],

        [statusLabel.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:2.0],
        [statusLabel.trailingAnchor constraintLessThanOrEqualToAnchor:langButton.leadingAnchor constant:-8.0],
        [statusLabel.centerYAnchor constraintEqualToAnchor:langButton.centerYAnchor],
    ]];

    _scrollView = scrollView;
    _textView = textView;
    _statusLabel = statusLabel;
    _langButton = langButton;
    _customContentView = container;
    [self applyLocalizedTextsAndReload:YES];
}

- (NSView *)contentView {
    if (!_customContentView) {
        [self buildUI];
    }
    return _customContentView;
}

- (void)checkScrollProgress {
    if (!_scrollView || !_textView) {
        return;
    }
    [_textView.layoutManager ensureLayoutForTextContainer:_textView.textContainer];
    NSRect usedRect = [_textView.layoutManager usedRectForTextContainer:_textView.textContainer];
    CGFloat contentHeight = usedRect.size.height + _textView.textContainerInset.height * 2.0;
    CGFloat docHeight = MAX(NSHeight(_textView.frame), contentHeight);
    NSRect visibleRect = _scrollView.documentVisibleRect;

    if (docHeight > 0.0 && (NSMaxY(visibleRect) >= docHeight - 24.0 || NSHeight(visibleRect) >= docHeight - 4.0)) {
        if (!_hasReachedBottom) {
            _hasReachedBottom = YES;
            [self applyLocalizedTextsAndReload:NO];
        }
        self.nextEnabled = YES;
    } else if (!_hasReachedBottom) {
        self.nextEnabled = NO;
    }
}

- (void)clipViewBoundsDidChange:(NSNotification *)note {
    (void)note;
    [self checkScrollProgress];
}

- (void)willEnterPane:(InstallerSectionDirection)dir {
    (void)dir;
    BOOL latestZh = SanctuaryLicenseDetectDefaultIsZh();
    BOOL changed = (latestZh != _isZh);
    _isZh = latestZh;
    if (!_customContentView) {
        [self buildUI];
    } else if (changed) {
        [self applyLocalizedTextsAndReload:YES];
    }
    self.nextEnabled = _hasReachedBottom;
}

- (void)didEnterPane:(InstallerSectionDirection)dir {
    (void)dir;
    self.nextEnabled = _hasReachedBottom;
    __weak SanctuaryLicensePane *weakSelf = self;
    dispatch_async(dispatch_get_main_queue(), ^{
        [weakSelf checkScrollProgress];
    });
}

- (BOOL)shouldExitPane:(InstallerSectionDirection)dir {
    if (dir == InstallerDirectionForward && !_hasReachedBottom) {
        return NO;
    }
    return YES;
}

- (void)dealloc {
    [[NSNotificationCenter defaultCenter] removeObserver:self];
}

@end

@interface SanctuaryLicenseSection : InstallerSection {
    SanctuaryLicensePane *_licensePane;
}
@end

@implementation SanctuaryLicenseSection

- (NSString *)title {
    return SanctuaryLicenseDetectDefaultIsZh() ? @"许可" : @"License";
}

- (InstallerPane *)firstPane {
    if (!_licensePane) {
        _licensePane = [[SanctuaryLicensePane alloc] initWithSection:self];
    }
    return _licensePane;
}

@end
