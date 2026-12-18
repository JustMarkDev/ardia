#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>

#import "ArdiaCore.h"

NS_ASSUME_NONNULL_BEGIN

typedef void (^ACCaptureReply)(NSDictionary *_Nullable payload, NSData *_Nullable bytes, NSString *_Nullable error);

void ACNotePageShown(ArdiaCoreTab *tab, BOOL shown);
void ACPageDocumentCommitted(ArdiaCoreTab *tab);
void ACClearPageFrame(ArdiaCoreTab *tab);
void ACCaptureTakeFrame(ArdiaCoreTab *tab, ACCaptureReply reply);
void ACCaptureCopyArea(uint64_t frame, CGRect pixels, CGSize points, ACCaptureReply reply);
void ACCaptureBeginCopy(uint64_t tab, uint64_t job);
void ACCaptureTabMoved(uint64_t tab);
void ACCaptureCopyImage(NSData *encoded, CGSize points, uint64_t job, ACCaptureReply reply);
void ACCaptureCancelCopy(uint64_t job);
BOOL ACCaptureCopyIsLive(uint64_t job);
void ACCaptureRelease(uint64_t frame);

NS_ASSUME_NONNULL_END
