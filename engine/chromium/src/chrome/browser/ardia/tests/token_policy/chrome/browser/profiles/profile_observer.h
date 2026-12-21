#pragma once

class Profile;

class ProfileObserver {
 public:
  virtual ~ProfileObserver() = default;
  virtual void OnOffTheRecordProfileCreated(Profile*) {}
  virtual void OnProfileWillBeDestroyed(Profile*) {}
};
