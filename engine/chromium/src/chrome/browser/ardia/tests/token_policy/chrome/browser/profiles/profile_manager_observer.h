#pragma once

class Profile;

class ProfileManagerObserver {
 public:
  virtual ~ProfileManagerObserver() = default;
  virtual void OnProfileAdded(Profile*) {}
  virtual void OnProfileManagerDestroying() {}
};
