#ifndef ARDIA_WIN_REGION_SHAPE_H_
#define ARDIA_WIN_REGION_SHAPE_H_

#include <algorithm>
#include <cmath>
#include <vector>

namespace ardia_win::region_shape {

struct Row {
  int left = 0;
  int top = 0;
  int right = 0;
  int bottom = 0;

  bool operator==(const Row&) const = default;
};

inline int FittedRadius(int width, int height, int radius) {
  if (width <= 0 || height <= 0 || radius <= 0) {
    return 0;
  }
  return std::min(radius, std::min(width, height) / 2);
}

inline int RowInset(int radius, int row) {
  if (radius <= 0 || row < 0 || row >= radius) {
    return 0;
  }
  const double r = static_cast<double>(radius);
  const double rise = r - (static_cast<double>(row) + 0.5);
  const double reach = std::sqrt(std::max(0.0, r * r - rise * rise));
  return std::clamp(static_cast<int>(std::ceil(r - reach - 0.5)), 0, radius);
}

inline std::vector<Row> RoundedRows(int left,
                                    int top,
                                    int right,
                                    int bottom,
                                    int radius) {
  std::vector<Row> rows;
  if (right <= left || bottom <= top) {
    return rows;
  }
  const int corner = FittedRadius(right - left, bottom - top, radius);
  rows.reserve(2 * static_cast<size_t>(corner) + 1);
  for (int row = 0; row < corner; ++row) {
    const int inset = RowInset(corner, row);
    rows.push_back({left + inset, top + row, right - inset, top + row + 1});
  }
  if (bottom - corner > top + corner) {
    rows.push_back({left, top + corner, right, bottom - corner});
  }
  for (int row = corner - 1; row >= 0; --row) {
    const int inset = RowInset(corner, row);
    rows.push_back(
        {left + inset, bottom - row - 1, right - inset, bottom - row});
  }
  return rows;
}

struct Corners {
  int top_left = 0;
  int top_right = 0;
  int bottom_right = 0;
  int bottom_left = 0;

  bool operator==(const Corners&) const = default;

  bool IsSquare() const {
    return top_left <= 0 && top_right <= 0 && bottom_right <= 0 &&
           bottom_left <= 0;
  }
};

inline Corners AtLeast(const Corners& corners,
                       int top_radius,
                       int bottom_radius) {
  return {std::max(corners.top_left, top_radius),
          std::max(corners.top_right, top_radius),
          std::max(corners.bottom_right, bottom_radius),
          std::max(corners.bottom_left, bottom_radius)};
}

inline Corners AtLeast(const Corners& corners, int radius) {
  return AtLeast(corners, radius, radius);
}

inline int ConcentricCorner(int window_radius, int from_side, int from_end) {
  if (window_radius <= 0) {
    return 0;
  }
  const int gap = std::max({from_side, from_end, 0});
  return gap < window_radius ? window_radius - gap : 0;
}

inline Corners WindowCorners(int x,
                             int y,
                             int width,
                             int height,
                             int window_width,
                             int window_height,
                             int window_radius) {
  const int right_gap = window_width - (x + width);
  const int bottom_gap = window_height - (y + height);
  return {ConcentricCorner(window_radius, x, y),
          ConcentricCorner(window_radius, right_gap, y),
          ConcentricCorner(window_radius, right_gap, bottom_gap),
          ConcentricCorner(window_radius, x, bottom_gap)};
}

inline int EdgeInset(int top_radius, int bottom_radius, int row, int rows) {
  const int from_bottom = rows - 1 - row;
  return std::max(
      top_radius > 0 && row < top_radius ? RowInset(top_radius, row) : 0,
      bottom_radius > 0 && from_bottom < bottom_radius
          ? RowInset(bottom_radius, from_bottom)
          : 0);
}

inline std::vector<Row> CorneredRows(int left,
                                     int top,
                                     int right,
                                     int bottom,
                                     const Corners& corners) {
  std::vector<Row> rows;
  const int width = right - left;
  const int height = bottom - top;
  if (width <= 0 || height <= 0) {
    return rows;
  }
  const Corners fitted = {FittedRadius(width, height, corners.top_left),
                          FittedRadius(width, height, corners.top_right),
                          FittedRadius(width, height, corners.bottom_right),
                          FittedRadius(width, height, corners.bottom_left)};
  int row = 0;
  while (row < height) {
    const int left_inset =
        EdgeInset(fitted.top_left, fitted.bottom_left, row, height);
    const int right_inset =
        EdgeInset(fitted.top_right, fitted.bottom_right, row, height);
    int end = row + 1;
    while (end < height &&
           EdgeInset(fitted.top_left, fitted.bottom_left, end, height) ==
               left_inset &&
           EdgeInset(fitted.top_right, fitted.bottom_right, end, height) ==
               right_inset) {
      ++end;
    }
    rows.push_back(
        {left + left_inset, top + row, right - right_inset, top + end});
    row = end;
  }
  return rows;
}

}

#endif
