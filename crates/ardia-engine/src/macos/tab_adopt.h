#pragma once

#import <Foundation/Foundation.h>

namespace ardia_tab_adopt {

template <typename Tab, typename Delegate>
bool Adopt(Tab *tab, Delegate *delegate) {
  if (!tab || [tab delegate] == (id)delegate) return false;
  [tab setDelegate:delegate];
  if (![tab loading]) return true;
  [delegate tabDidChangeLoading:tab];
  [delegate tabDidChangeProgress:tab];
  return true;
}

}
