#include <cassert>
#include <cstdio>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "components/password_manager/core/browser/password_store/password_store_interface.h"

void ac_passwords_logins(ardia::Call& call);

namespace {

using password_manager::PasswordStoreConsumer;
using password_manager::PasswordStoreInterface;
using password_manager::PasswordString;
using password_manager::StoredCredential;

struct Row {
  std::string realm;
  std::u16string username;
  std::u16string password;
  bool blocked = false;
  bool federated = false;
};

StoredCredential Make(const Row& row) {
  StoredCredential credential;
  credential.signon_realm = row.realm;
  credential.url = GURL(row.realm);
  credential.username_value = row.username;
  credential.password_value = PasswordString(std::u16string(row.password));
  credential.blocked_by_user = row.blocked;
  credential.federation_origin.valid = row.federated;
  return credential;
}

StoredCredential Copy(const StoredCredential& from) {
  StoredCredential to;
  to.signon_realm = from.signon_realm;
  to.url = from.url;
  to.federation_origin = from.federation_origin;
  to.username_value = from.username_value;
  to.password_value = PasswordString(from.password_value.value());
  to.blocked_by_user = from.blocked_by_user;
  return to;
}

base::SequencedTaskRunner& Runner() { return *base::SequencedTaskRunner::GetCurrentDefault(); }

class FakeStore : public PasswordStoreInterface {
 public:
  std::vector<StoredCredential> rows;
  bool fails = false;

  void Seed(const std::vector<Row>& seeded) {
    for (const Row& row : seeded) {
      rows.push_back(Make(row));
    }
  }

  void GetAllLogins(base::WeakPtr<PasswordStoreConsumer> consumer) override {
    Runner().PostTask(FROM_HERE, base::OnceClosure([this, consumer]() {
      PasswordStoreConsumer* target = consumer.get();
      if (!target) return;
      if (fails) {
        return target->OnGetPasswordStoreResultsOrErrorFrom(
            this, base::unexpected<password_manager::PasswordStoreBackendError>{});
      }
      std::vector<StoredCredential> snapshot;
      for (const StoredCredential& row : rows) snapshot.push_back(Copy(row));
      target->OnGetPasswordStoreResultsOrErrorFrom(this, std::move(snapshot));
    }));
  }

  void AddLogin(StoredCredential, base::OnceClosure) override { assert(false); }
  void UpdateLogins(std::vector<StoredCredential>, base::OnceClosure) override { assert(false); }
};

struct World {
  Profile profile;
  std::shared_ptr<FakeStore> profile_store = std::make_shared<FakeStore>();
  std::shared_ptr<FakeStore> account_store = std::make_shared<FakeStore>();

  World() {
    profile.profile_store = profile_store;
    profile.account_store = account_store;
  }
};

ardia::Outcome Read(World& world) {
  ardia::Outcome outcome;
  ardia::Call call(&world.profile, {}, std::nullopt, &outcome);
  ac_passwords_logins(call);
  Runner().RunAll();
  assert(outcome.replies == 1);
  return outcome;
}

void Expect(const ardia::Outcome& outcome, const std::string& json) {
  if (!outcome.ok || outcome.json != json) {
    std::fprintf(stderr, "expected %s\n     got %s (ok=%d error=%s)\n", json.c_str(), outcome.json.c_str(),
                 outcome.ok, outcome.error.c_str());
    std::abort();
  }
}

void ExpectError(const ardia::Outcome& outcome, const std::string& error) {
  if (outcome.ok || !outcome.json.empty() || outcome.error != error) {
    std::fprintf(stderr, "expected error %s, got ok=%d error=%s json=%s\n", error.c_str(), outcome.ok,
                 outcome.error.c_str(), outcome.json.c_str());
    std::abort();
  }
}

void ALoginWithAnEmptyPasswordIsListedAsPasswordlessNotLeftOut() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"ann", u"pw-a"}, {"https://b.test/", u"bob", u""}});
  Expect(Read(world),
         R"({"logins":[{"realm":"https://a.test/","username":"ann","password":"pw-a","created":0,"modified":0},)"
         R"({"realm":"https://b.test/","username":"bob","passwordless":true,"created":0,"modified":0}]})");
}

void AnEmptyPasswordInTheAccountStoreIsListedToo() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"ann", u"pw-a"}});
  world.account_store->Seed({{"https://b.test/", u"bob", u""}});
  Expect(Read(world),
         R"({"logins":[{"realm":"https://a.test/","username":"ann","password":"pw-a","created":0,"modified":0},)"
         R"({"realm":"https://b.test/","username":"bob","passwordless":true,"created":0,"modified":0}]})");
}

void TheOnlyLoginWithAnEmptyPasswordIsNotAnEmptyList() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"ann", u""}});
  Expect(Read(world),
         R"({"logins":[{"realm":"https://a.test/","username":"ann","passwordless":true,"created":0,"modified":0}]})");
}

void SitesNeverToSaveAndFederatedSignInsAreLeftOut() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"", u"", true},
                             {"https://b.test/", u"bob", u"", false, true},
                             {"https://c.test/", u"cat", u"pw-c", true},
                             {"https://d.test/", u"dan", u"pw-d"}});
  Expect(Read(world),
         R"({"logins":[{"realm":"https://d.test/","username":"dan","password":"pw-d","created":0,"modified":0}]})");
}

void AStoreThatCannotBeReadFailsTheWholeRead() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"ann", u"pw-a"}});
  world.account_store->fails = true;
  ExpectError(Read(world), "unreadable");
}

}

int main() {
  ALoginWithAnEmptyPasswordIsListedAsPasswordlessNotLeftOut();
  AnEmptyPasswordInTheAccountStoreIsListedToo();
  TheOnlyLoginWithAnEmptyPasswordIsNotAnEmptyList();
  SitesNeverToSaveAndFederatedSignInsAreLeftOut();
  AStoreThatCannotBeReadFailsTheWholeRead();
  std::puts("passwords logins scenarios passed");
  return 0;
}
