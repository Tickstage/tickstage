// Finder 入口。exec 保持同一进程，MyGo 负责窗口、事件循环和退出。
#import <AppKit/AppKit.h>
#include <sys/stat.h>
#include <unistd.h>

static NSFileManager *fm;
static BOOL checkOnly;

static void fail(NSString *message) __attribute__((noreturn));
static void fail(NSString *message) {
    fprintf(stderr, "%s\n", message.UTF8String);
    if (!checkOnly) {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        [NSApp activateIgnoringOtherApps:YES];
        NSAlert *alert = [NSAlert new];
        alert.messageText = @"Tickstage 无法启动";
        alert.informativeText = message;
        [alert runModal];
    }
    exit(1);
}

static NSString *join(NSString *base, NSString *name) {
    return [base stringByAppendingPathComponent:name];
}

static void put(const char *name, NSString *value) {
    if (setenv(name, value.fileSystemRepresentation, 1)) fail(@"无法设置启动环境。");
}

static BOOL works(NSString *path, NSArray *args) {
    if (!path.isAbsolutePath || ![fm isExecutableFileAtPath:path]) return NO;
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:path];
    task.arguments = args;
    task.standardOutput = task.standardError = NSFileHandle.fileHandleWithNullDevice;
    if (![task launchAndReturnError:nil]) return NO;
    [task waitUntilExit];
    return task.terminationStatus == 0;
}

static void tools(NSDictionary *env) {
    NSMutableArray *dirs = [NSMutableArray arrayWithObjects:@"/opt/homebrew/bin", @"/usr/local/bin", nil];
    NSString *nvm = join(env[@"NVM_DIR"] ?: join(NSHomeDirectory(), @".nvm"), @"versions/node");
    NSArray *versions = [fm contentsOfDirectoryAtPath:nvm error:nil];
    for (NSString *v in [versions sortedArrayUsingComparator:^NSComparisonResult(NSString *a, NSString *b) {
        return [b compare:a options:NSNumericSearch];
    }]) {
        if ([v hasPrefix:@"v"]) [dirs addObject:join(join(nvm, v), @"bin")];
    }
    [dirs addObjectsFromArray:[env[@"PATH"] ?: @"" componentsSeparatedByString:@":"]];
    [dirs addObject:@"/usr/bin"];
    NSString *node = nil, *pythonDir = nil;
    for (NSString *dir in dirs) {
        if (!dir.isAbsolutePath) continue;
        NSString *n = env[@"TICKSTAGE_NODE"] ?: join(dir, @"node");
        if (works(n, @[@"-e", @"process.exit(+process.versions.node.split('.')[0] >= 24 ? 0 : 1)"])) {
            node = n;
            break;
        }
        if (env[@"TICKSTAGE_NODE"]) break;
    }
    for (NSString *dir in dirs) {
        NSString *d = env[@"TICKSTAGE_PYTHON_DIR"] ?: dir;
        if (works(join(d, @"python3"), @[@"-I", @"-S", @"-B", @"-c",
                @"import sys; sys.exit(sys.version_info < (3, 9))"])) {
            pythonDir = d;
            break;
        }
        if (env[@"TICKSTAGE_PYTHON_DIR"]) break;
    }
    if (!node) fail(@"找不到 Node.js 24 或更高版本。请检查 Homebrew、nvm 或 TICKSTAGE_NODE 指定的可执行文件。");
    if (!pythonDir) fail(@"找不到 Python 3.9 或更高版本。请检查 python3 或 TICKSTAGE_PYTHON_DIR 指定的目录。");
    put("TICKSTAGE_NODE", node);
    put("STUDIO_NODE", node);
    put("PATH", [@[pythonDir, node.stringByDeletingLastPathComponent, @"/usr/bin", @"/bin",
                   @"/usr/sbin", @"/sbin"] componentsJoinedByString:@":"]);
}

// 在同一文件系统内先完整复制再发布；并发首启也不能覆盖已存在的工作区。
static void seed(NSString *source, NSString *dest) {
    struct stat st;
    if (lstat(dest.fileSystemRepresentation, &st) == 0) {
        if (!S_ISDIR(st.st_mode)) fail([@"数据目录不可用：" stringByAppendingString:dest]);
        return;
    }
    NSError *error = nil;
    NSString *temp = join(dest.stringByDeletingLastPathComponent, NSUUID.UUID.UUIDString);
    if (![fm copyItemAtPath:source toPath:temp error:&error]) fail(error.localizedDescription);
    if (renamex_np(temp.fileSystemRepresentation, dest.fileSystemRepresentation, RENAME_EXCL)) {
        if (errno != EEXIST || lstat(dest.fileSystemRepresentation, &st) || !S_ISDIR(st.st_mode))
            fail([@"无法初始化目录：" stringByAppendingString:dest]);
        [fm removeItemAtPath:temp error:nil];
    }
}

// 工作区里的运行时链接指向个人数据中的版本副本，不指向 .app。升级仅切换受管链接。
static void linkRuntime(NSString *workspace, NSString *runtime, NSString *name) {
    NSString *link = join(workspace, name), *target = join(runtime, name);
    NSString *old = [fm destinationOfSymbolicLinkAtPath:link error:nil];
    if ([old isEqualToString:target]) return;
    if (old && ![old hasPrefix:[runtime.stringByDeletingLastPathComponent stringByAppendingString:@"/"]])
        fail([@"保留现有链接，无法安装运行时：" stringByAppendingString:link]);
    NSString *temp = join(workspace, NSUUID.UUID.UUIDString);
    NSError *error = nil;
    if (![fm createSymbolicLinkAtPath:temp withDestinationPath:target error:&error])
        fail(error.localizedDescription);
    if (renamex_np(temp.fileSystemRepresentation, link.fileSystemRepresentation, old ? 0 : RENAME_EXCL)) {
        if (![[fm destinationOfSymbolicLinkAtPath:link error:nil] isEqualToString:target])
            fail([@"请检查工作区中的同名文件：" stringByAppendingString:link]);
        [fm removeItemAtPath:temp error:nil];
    }
}

int main(int argc, char **argv) {
    @autoreleasepool {
        umask(0077);
        checkOnly = argc == 2 && strcmp(argv[1], "--check-runtime") == 0;
        fm = NSFileManager.defaultManager;
        NSBundle *app = NSBundle.mainBundle;
        NSDictionary *env = NSProcessInfo.processInfo.environment;
        unsetenv("NODE_OPTIONS");
        unsetenv("NODE_PATH");
        unsetenv("NODE_COMPILE_CACHE");
        NSString *bin = app.executablePath.stringByDeletingLastPathComponent;
        NSDictionary *helpers = @{@"TICKSTAGE_PROJECT_BIN": @"tickstage-project", @"TICKSTAGE_VIEWD": @"tickstage-viewd",
                                  @"STUDIO_DIRECTOR_BIN": @"studio-director", @"STUDIO_FX_BIN": @"studio-fx"};
        NSString *desktop = join(bin, @"tickstage-desktop");
        for (NSString *name in [helpers.allValues arrayByAddingObject:@"tickstage-desktop"]) {
            if (![fm isExecutableFileAtPath:join(bin, name)])
                fail([@"应用包不完整，请重新构建。缺少程序 " stringByAppendingString:name]);
        }
        tools(env);
        if (checkOnly) return 0;
        NSString *data = env[@"TICKSTAGE_DATA_DIR"] ?: join(NSHomeDirectory(), @"Library/Application Support/Tickstage");
        if (!data.isAbsolutePath) fail(@"TICKSTAGE_DATA_DIR 需要绝对路径。");
        NSString *versions = join(data, @"Runtime");
        NSString *runtime = join(versions, [app objectForInfoDictionaryKey:@"TickstageRuntime"]);
        NSString *workspace = join(data, @"Workspace");
        NSError *error = nil;
        if (![fm createDirectoryAtPath:versions withIntermediateDirectories:YES attributes:nil error:&error])
            fail(error.localizedDescription);
        seed(join(app.resourcePath, @"Runtime"), runtime);
        seed(join(app.resourcePath, @"Samples"), workspace);
        for (NSString *name in @[@"sdk", @"desktop", @"agent", @"local", @"package.json"])
            linkRuntime(workspace, runtime, name);
        for (NSString *key in helpers) put(key.UTF8String, join(bin, helpers[key]));
        put("TICKSTAGE_ROOT", workspace);
        put("STUDIO_ROOT", workspace);
        put("STUDIO_SDK_CLI", join(workspace, @"sdk/src/cli.ts"));
        put("TICKSTAGE_CONFIG_DIR", env[@"TICKSTAGE_CONFIG_DIR"] ?: join(data, @"Settings"));
        if (chdir(workspace.fileSystemRepresentation)) fail(@"无法打开个人工作区。");
        argv[0] = (char *)desktop.fileSystemRepresentation;
        execv(argv[0], argv);
        fail(@"MyGo 客户端启动失败，请检查应用包和本机架构。");
    }
}
