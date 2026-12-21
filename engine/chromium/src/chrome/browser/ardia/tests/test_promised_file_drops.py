from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[7]
PATCH = REPO / 'engine/patches/chromium-promised-file-drops.patch'


def post_image():
    lines = PATCH.read_text().split('\n')
    return '\n'.join(line[1:] for line in lines if line[:1] in (' ', '+') and not line.startswith('+++'))


def block(text, start, end_marker=None):
    begin = text.index(start)
    if end_marker:
        return text[begin:text.index(end_marker, begin) + len(end_marker)]
    brace = text.index('{', begin)
    depth = 1
    at = brace + 1
    while depth:
        depth += (text[at] == '{') - (text[at] == '}')
        at += 1
    return text[begin:at]


HARNESS = r'''#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <copyfile.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <cstdio>
#include <map>
#include <memory>
#include <string>
#include <utility>
#include <vector>

static int failures = 0;
#define EXPECT(...) do { if (!(__VA_ARGS__)) { ++failures; fprintf(stderr, "line %d: expected %s\n", __LINE__, #__VA_ARGS__); } } while (0)

namespace base::apple {
std::string NSURLToFilePath(NSURL* url) { return url.path.UTF8String; }
std::string NSStringToFilePath(NSString* string) { return string.UTF8String; }
}
struct DroppedFile {
  std::string path;
  std::string display_name;
  DroppedFile(std::string p, std::string d) : path(std::move(p)), display_name(std::move(d)) {}
};
struct DropData {
  bool did_originate_from_renderer = false;
  std::vector<DroppedFile> filenames;
  std::vector<uint8_t> file_contents;
};
namespace remote_cocoa::mojom {
struct DraggingInfo {};
using DraggingInfoPtr = std::unique_ptr<DraggingInfo>;
}
struct FakeHost {
  int performs = 0;
  int exits = 0;
  void DraggingExited() { ++exits; }
  void PerformDragOperation(remote_cocoa::mojom::DraggingInfoPtr info, bool* result) {
    EXPECT(info != nullptr);
    *result = true;
    ++performs;
  }
};

namespace {
HELPERS
}

static NSMutableSet<NSString*>* destinations;

@interface FakeReceiver : NSObject
@property(nonatomic, copy) NSArray<NSString*>* fileTypes;
@property(nonatomic, copy) NSArray<NSString*>* fileNames;
@property(nonatomic, copy) NSArray<NSString*>* writes;
@property(nonatomic) BOOL fails;
@property(nonatomic) BOOL symlinks;
@property(nonatomic) BOOL swapsAfterwards;
@property(nonatomic) double delay;
@end
@implementation FakeReceiver
- (void)receivePromisedFilesAtDestination:(NSURL*)destination
                                  options:(NSDictionary*)options
                           operationQueue:(NSOperationQueue*)queue
                                   reader:(void (^)(NSURL*, NSError*))reader {
  [destinations addObject:destination.path];
  NSArray<NSString*>* writes = self.writes;
  BOOL fails = self.fails;
  BOOL symlinks = self.symlinks;
  BOOL swaps = self.swapsAfterwards;
  double delay = self.delay;
  [writes enumerateObjectsUsingBlock:^(NSString* name, NSUInteger order, BOOL*) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)((delay * (double)(order + 1)) * NSEC_PER_SEC)),
                   dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
      NSURL* written = [destination URLByAppendingPathComponent:name];
      if (symlinks) {
        [NSFileManager.defaultManager createSymbolicLinkAtPath:written.path withDestinationPath:@"/etc/hosts" error:nil];
      } else if (!fails) {
        [[@"promised bytes" dataUsingEncoding:NSUTF8StringEncoding] writeToURL:written atomically:YES];
      }
      [queue addOperationWithBlock:^{
        reader(written, fails ? [NSError errorWithDomain:@"test" code:1 userInfo:nil] : nil);
        if (swaps) {
          [NSFileManager.defaultManager removeItemAtURL:written error:nil];
          [NSFileManager.defaultManager createSymbolicLinkAtPath:written.path withDestinationPath:@"/etc/hosts" error:nil];
        }
      }];
    });
  }];
}
@end

@interface WebContentsViewCocoa : NSObject
- (void)ardiaPlacePromisedFilesInDropData:(DropData&)dropData fromPasteboard:(NSPasteboard*)pboard;
- (BOOL)ardiaReceivePromisedFiles:(NSArray<NSFilePromiseReceiver*>*)receivers
                           images:(NSArray<NSData*>*)images
                     draggingInfo:(remote_cocoa::mojom::DraggingInfoPtr)draggingInfo;
- (void)ardiaRemoveDropFolders;
@end
@implementation WebContentsViewCocoa {
 @public
  FakeHost* _host;
  uint64_t _ardiaDropGeneration;
  NSURL* __strong _ardiaPromisedFolder;
  NSArray<NSURL*>* __strong _ardiaPromisedFiles;
  std::map<uint64_t, ArdiaPromisedDrop> _ardiaPromisedDrops;
  NSMutableArray<NSURL*>* __strong _ardiaDeliveredDropFolders;
}
METHODS
@end

@interface PromiseWithData : NSFilePromiseProvider
@end
@implementation PromiseWithData
- (NSArray<NSPasteboardType>*)writableTypesForPasteboard:(NSPasteboard*)pasteboard {
  return [[super writableTypesForPasteboard:pasteboard] arrayByAddingObject:NSPasteboardTypePNG];
}
- (id)pasteboardPropertyListForType:(NSPasteboardType)type {
  if ([type isEqualToString:NSPasteboardTypePNG]) return [@"png" dataUsingEncoding:NSUTF8StringEncoding];
  return [super pasteboardPropertyListForType:type];
}
- (NSPasteboardWritingOptions)writingOptionsForType:(NSPasteboardType)type pasteboard:(NSPasteboard*)pasteboard {
  if ([type isEqualToString:NSPasteboardTypePNG]) return 0;
  return [super writingOptionsForType:type pasteboard:pasteboard];
}
@end

@interface Namer : NSObject <NSFilePromiseProviderDelegate>
@property(nonatomic, copy) NSString* name;
@end
@implementation Namer
- (NSString*)filePromiseProvider:(NSFilePromiseProvider*)provider fileNameForType:(NSString*)type { return self.name; }
- (void)filePromiseProvider:(NSFilePromiseProvider*)provider writePromiseToURL:(NSURL*)url completionHandler:(void (^)(NSError*))done { done(nil); }
@end

static bool WaitFor(bool (^condition)(void)) {
  for (int spin = 0; spin < 500; ++spin) {
    if (condition()) return true;
    [[NSRunLoop mainRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
  }
  return condition();
}

static bool Exists(NSURL* url) { return [NSFileManager.defaultManager fileExistsAtPath:url.path]; }

static NSFilePromiseReceiver* Receiver(NSString* writes, BOOL fails, double delay) {
  FakeReceiver* receiver = [FakeReceiver new];
  receiver.fileTypes = @[ @"public.png" ];
  receiver.fileNames = @[];
  receiver.writes = @[ writes ];
  receiver.fails = fails;
  receiver.delay = delay;
  return (NSFilePromiseReceiver*)receiver;
}

static NSString* NameFor(NSString* suggested, NSString* type) {
  NSPasteboardItem* item = [NSPasteboardItem new];
  if (suggested) [item setString:suggested forType:@"com.apple.pasteboard.promised-suggested-file-name"];
  FakeReceiver* receiver = [FakeReceiver new];
  receiver.fileTypes = type ? @[ type ] : @[];
  return ArdiaPromisedFileName(item, (NSFilePromiseReceiver*)receiver);
}

static DropData PlaceFromPasteboard(WebContentsViewCocoa* view, NSArray<NSString*>* names, NSArray<Namer*>* namers) {
  NSPasteboard* board = [NSPasteboard pasteboardWithUniqueName];
  [board clearContents];
  NSMutableArray* providers = [NSMutableArray array];
  for (NSUInteger index = 0; index < names.count; ++index) {
    namers[index].name = names[index];
    [providers addObject:[[NSFilePromiseProvider alloc] initWithFileType:@"public.png" delegate:namers[index]]];
  }
  [board writeObjects:providers];
  DropData data;
  [view ardiaPlacePromisedFilesInDropData:data fromPasteboard:board];
  [board releaseGlobally];
  return data;
}

int main() {
  @autoreleasepool {
    [[NSRunLoop mainRunLoop] addPort:[NSMachPort port] forMode:NSDefaultRunLoopMode];
    destinations = [NSMutableSet set];
    EXPECT([NameFor(@"shots/Screenshot 1.png", @"public.png") isEqualToString:@"Screenshot 1.png"]);
    EXPECT([NameFor(@"..", @"com.compuserve.gif") isEqualToString:@"Untitled.gif"]);
    EXPECT([NameFor(@"/", @"org.webmproject.webp") isEqualToString:@"Untitled.webp"]);
    EXPECT([NameFor(nil, @"public.plain-text") isEqualToString:@"Untitled.txt"]);
    EXPECT([NameFor(@"", @"public.heic") isEqualToString:@"Untitled.heic"]);
    EXPECT([NameFor(nil, @"com.example.unknown-kind") isEqualToString:@"Untitled"]);
    EXPECT([NameFor(nil, nil) isEqualToString:@"Untitled"]);
    EXPECT([NameFor(@"a/../../etc/passwd", @"public.png") isEqualToString:@"passwd"]);
    EXPECT(ArdiaIsPlainFileName(@"ok.png"));
    EXPECT(!ArdiaIsPlainFileName(nil) && !ArdiaIsPlainFileName(@"") && !ArdiaIsPlainFileName(@".") &&
           !ArdiaIsPlainFileName(@".."));
    EXPECT(!ArdiaIsPlainFileName(@"../escape") && !ArdiaIsPlainFileName(@"a/b"));
    EXPECT(!ArdiaIsPlainFileName([NSString stringWithFormat:@"a%Cb", (unichar)0]));
    for (NSString* type in NSFilePromiseReceiver.readableDraggedTypes) {
      EXPECT([ArdiaPromisedFileAndImageDragTypes() containsObject:type]);
    }

    static FakeHost host;
    WebContentsViewCocoa* view = [WebContentsViewCocoa new];
    view->_host = &host;
    NSArray<Namer*>* namers = @[ [Namer new], [Namer new] ];

    DropData data = PlaceFromPasteboard(view, @[ @"one.png", @"two.png" ], namers);
    EXPECT(data.filenames.size() == 2);
    EXPECT(data.filenames.size() == 2 && data.filenames[0].display_name == "one.png" &&
           data.filenames[1].display_name == "two.png");
    NSURL* first = [NSURL fileURLWithPath:@(data.filenames[0].path.c_str())];
    NSURL* second = [NSURL fileURLWithPath:@(data.filenames[1].path.c_str())];
    NSURL* folder = first.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent;
    NSURL* staging = [folder URLByAppendingPathComponent:@"staging"];
    EXPECT([first.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent.lastPathComponent isEqualToString:@"delivered"]);
    EXPECT([second.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent isEqual:folder]);
    EXPECT(!Exists(folder));
    EXPECT([view ardiaReceivePromisedFiles:@[ Receiver(@"one.png", NO, 0), Receiver(@"renamed by source.png", NO, 0.05) ]
                                    images:@[]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return host.performs == 1; }));
    EXPECT(host.exits == 0);
    EXPECT(Exists(first) && Exists(second));
    EXPECT(destinations.count == 1 && [destinations containsObject:staging.path]);
    EXPECT(WaitFor(^{ return !Exists(staging); }));
    NSString* bytes = [NSString stringWithContentsOfURL:second encoding:NSUTF8StringEncoding error:nil];
    EXPECT([bytes isEqualToString:@"promised bytes"]);
    NSDictionary* mode = [NSFileManager.defaultManager attributesOfItemAtPath:folder.path error:nil];
    EXPECT([mode[NSFilePosixPermissions] shortValue] == 0700);
    EXPECT(view->_ardiaPromisedDrops.empty());

    DropData failing = PlaceFromPasteboard(view, @[ @"ok.png", @"broken.png" ], namers);
    NSURL* failed = [[NSURL fileURLWithPath:@(failing.filenames[0].path.c_str())]
                         .URLByDeletingLastPathComponent.URLByDeletingLastPathComponent URLByDeletingLastPathComponent];
    EXPECT([view ardiaReceivePromisedFiles:@[ Receiver(@"ok.png", NO, 0), Receiver(@"broken.png", YES, 0.05) ]
                                    images:@[]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return host.exits == 1; }));
    EXPECT(host.performs == 1);
    EXPECT(WaitFor(^{ return !Exists(failed); }));

    DropData abandoned = PlaceFromPasteboard(view, @[ @"late.png" ], namers);
    NSURL* left = [[NSURL fileURLWithPath:@(abandoned.filenames[0].path.c_str())]
                       .URLByDeletingLastPathComponent.URLByDeletingLastPathComponent URLByDeletingLastPathComponent];
    EXPECT([view ardiaReceivePromisedFiles:@[ Receiver(@"late.png", NO, 0.2) ]
                                    images:@[]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    DropData next;
    next.filenames.emplace_back("/tmp/finder.png", "finder.png");
    [view ardiaPlacePromisedFilesInDropData:next fromPasteboard:[NSPasteboard pasteboardWithUniqueName]];
    EXPECT(next.filenames.size() == 1);
    EXPECT(WaitFor(^{ return view->_ardiaPromisedDrops.empty(); }));
    EXPECT(host.performs == 1 && host.exits == 1);
    EXPECT(WaitFor(^{ return !Exists(left); }));

    DropData linked = PlaceFromPasteboard(view, @[ @"link.png" ], namers);
    NSURL* linkedFolder = [[NSURL fileURLWithPath:@(linked.filenames[0].path.c_str())]
                               .URLByDeletingLastPathComponent.URLByDeletingLastPathComponent URLByDeletingLastPathComponent];
    FakeReceiver* linking = (FakeReceiver*)Receiver(@"link.png", NO, 0);
    linking.symlinks = YES;
    EXPECT([view ardiaReceivePromisedFiles:@[ (NSFilePromiseReceiver*)linking ]
                                    images:@[]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return host.exits == 2; }));
    EXPECT(host.performs == 1);
    EXPECT(WaitFor(^{ return !Exists(linkedFolder); }));

    DropData several = PlaceFromPasteboard(view, @[ @"burst.png" ], namers);
    NSURL* burst = [NSURL fileURLWithPath:@(several.filenames[0].path.c_str())];
    FakeReceiver* many = (FakeReceiver*)Receiver(@"burst.png", NO, 0.15);
    many.fileNames = @[ @"burst.png", @"burst 2.png" ];
    many.writes = @[ @"burst.png", @"burst 2.png" ];
    EXPECT([view ardiaReceivePromisedFiles:@[ (NSFilePromiseReceiver*)many ]
                                    images:@[]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return Exists(burst); }));
    [[NSRunLoop mainRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
    EXPECT(host.performs == 1);
    EXPECT(WaitFor(^{ return host.performs == 2; }));

    DropData swapped = PlaceFromPasteboard(view, @[ @"swap.png" ], namers);
    NSURL* swappedFile = [NSURL fileURLWithPath:@(swapped.filenames[0].path.c_str())];
    FakeReceiver* swapping = (FakeReceiver*)Receiver(@"swap.png", NO, 0);
    swapping.swapsAfterwards = YES;
    EXPECT([view ardiaReceivePromisedFiles:@[ (NSFilePromiseReceiver*)swapping ]
                                    images:@[]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return host.performs == 3; }));
    NSDictionary* pinned = [NSFileManager.defaultManager attributesOfItemAtPath:swappedFile.path error:nil];
    EXPECT([pinned.fileType isEqualToString:NSFileTypeRegular]);
    EXPECT([[NSString stringWithContentsOfURL:swappedFile encoding:NSUTF8StringEncoding error:nil]
        isEqualToString:@"promised bytes"]);

    NSPasteboard* pictures = [NSPasteboard pasteboardWithUniqueName];
    [pictures clearContents];
    NSPasteboardItem* picture = [NSPasteboardItem new];
    NSData* pictureBytes = [@"png bytes" dataUsingEncoding:NSUTF8StringEncoding];
    [picture setData:pictureBytes forType:NSPasteboardTypePNG];
    [picture setData:[@"tiff bytes" dataUsingEncoding:NSUTF8StringEncoding] forType:NSPasteboardTypeTIFF];
    [pictures writeObjects:@[ picture ]];
    DropData bare;
    bare.file_contents = {9, 9, 9};
    [view ardiaPlacePromisedFilesInDropData:bare fromPasteboard:pictures];
    EXPECT(bare.filenames.size() == 1 && bare.file_contents.empty());
    EXPECT(bare.filenames.size() == 1 && bare.filenames[0].display_name == "Untitled.png");
    NSURL* bareFile = [NSURL fileURLWithPath:@(bare.filenames[0].path.c_str())];
    EXPECT([bareFile.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent.lastPathComponent isEqualToString:@"delivered"]);
    EXPECT([view ardiaReceivePromisedFiles:@[]
                                    images:@[ pictureBytes ]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return host.performs == 4; }));
    EXPECT([[NSData dataWithContentsOfURL:bareFile] isEqualToData:pictureBytes]);
    NSDictionary* bareMode = [NSFileManager.defaultManager attributesOfItemAtPath:bareFile.path error:nil];
    EXPECT([bareMode[NSFilePosixPermissions] shortValue] == 0600);

    DropData emptyImage = PlaceFromPasteboard(view, @[], namers);
    EXPECT(emptyImage.filenames.empty());
    DropData unreadable;
    [view ardiaPlacePromisedFilesInDropData:unreadable fromPasteboard:pictures];
    EXPECT(unreadable.filenames.size() == 1);
    EXPECT([view ardiaReceivePromisedFiles:@[]
                                    images:@[ [NSData data] ]
                              draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(WaitFor(^{ return host.exits == 3; }));
    EXPECT(host.performs == 4);
    [pictures releaseGlobally];

    NSPasteboard* mixed = [NSPasteboard pasteboardWithUniqueName];
    [mixed clearContents];
    namers[0].name = @"photo.heic";
    PromiseWithData* withData = [[PromiseWithData alloc] initWithFileType:@"public.heic" delegate:namers[0]];
    [mixed writeObjects:@[ withData ]];
    DropData both;
    both.file_contents = {1};
    [view ardiaPlacePromisedFilesInDropData:both fromPasteboard:mixed];
    EXPECT(both.filenames.size() == 1 && both.file_contents.empty());
    EXPECT(both.filenames.size() == 1 && both.filenames[0].display_name == "photo.heic");
    [mixed releaseGlobally];

    DropData mismatched = PlaceFromPasteboard(view, @[ @"a.png", @"b.png" ], namers);
    EXPECT(![view ardiaReceivePromisedFiles:@[ Receiver(@"a.png", NO, 0) ]
                                     images:@[]
                               draggingInfo:std::make_unique<remote_cocoa::mojom::DraggingInfo>()]);
    EXPECT(host.exits == 4 && host.performs == 4);

    DropData renderer;
    renderer.did_originate_from_renderer = true;
    NSPasteboard* board = [NSPasteboard pasteboardWithUniqueName];
    [board clearContents];
    namers[0].name = @"page.png";
    [board writeObjects:@[ [[NSFilePromiseProvider alloc] initWithFileType:@"public.png" delegate:namers[0]] ]];
    [view ardiaPlacePromisedFilesInDropData:renderer fromPasteboard:board];
    EXPECT(renderer.filenames.empty());
    DropData contents;
    contents.file_contents = {1, 2, 3};
    [view ardiaPlacePromisedFilesInDropData:contents fromPasteboard:board];
    EXPECT(contents.filenames.size() == 1 && contents.file_contents.empty());
    [board releaseGlobally];

    EXPECT(Exists(folder));
    [view ardiaRemoveDropFolders];
    EXPECT(WaitFor(^{ return !Exists(folder); }));
  }
  if (failures) {
    fprintf(stderr, "%d failures\n", failures);
    return 1;
  }
  printf("promised file drops passed\n");
  return 0;
}
'''


class PromisedFileDropTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == 'darwin' and shutil.which('clang++'), 'macOS AppKit is required')
    def test_each_promise_lands_before_the_drop_and_every_folder_has_an_owner(self):
        text = post_image()
        helpers = block(text, 'NSArray<NSString*>* ArdiaPromisedFileAndImageDragTypes() {',
                        '  remote_cocoa::mojom::DraggingInfoPtr dragging_info;\n};')
        methods = text[text.index('- (void)ardiaPlacePromisedFilesInDropData:'):]
        methods = block(methods, '- (void)ardiaPlacePromisedFilesInDropData:', None) + '\n' + '\n'.join(
            block(text, signature) for signature in (
                '- (BOOL)ardiaReceivePromisedFiles:', '- (void)ardiaPromisedFile:(NSUInteger)index',
                '- (void)ardiaFinishPromisedDrop:(uint64_t)generation {', '- (void)ardiaRemoveDropFolders {'))
        source = HARNESS.replace('HELPERS', helpers).replace('METHODS', methods)
        with tempfile.TemporaryDirectory(prefix='ardia-promised-drops-') as directory:
            unit = Path(directory) / 'drops.mm'
            unit.write_text(source)
            binary = Path(directory) / 'drops'
            build = subprocess.run(['clang++', '-std=c++20', '-fobjc-arc', '-Wall', '-Werror', str(unit),
                                    '-framework', 'AppKit', '-framework', 'UniformTypeIdentifiers', '-o', str(binary)],
                                   capture_output=True, text=True, timeout=180)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('promised file drops passed', result.stdout)


if __name__ == '__main__':
    unittest.main()
